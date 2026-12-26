use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use notif::{Notification, Priority};

use crate::inbox::VIDEOS;
use crate::mover::{free_path, is_free, move_file, place, set_aside};
use crate::{
    Candidate, Decision, Episodes, Error, Imported, Item, Kind, ParsedName, Pending, Refusal,
    State, TmdbClient, decide, episode_path, film_path, list, normalise, parse_episode, parse_film,
    subtitle_kind, subtitle_path,
};

/// Where titles are searched. A trait, so that the tests can replace TMDB.
pub trait Catalogue {
    /// Titles that look like this one.
    fn search(&self, kind: Kind, title: &str, year: Option<u16>) -> Result<Vec<Candidate>, Error>;
}

impl Catalogue for TmdbClient {
    fn search(&self, kind: Kind, title: &str, year: Option<u16>) -> Result<Vec<Candidate>, Error> {
        TmdbClient::search(self, kind, title, year)
    }
}

/// Where messages go. A trait, so that the tests can replace Telegram.
pub trait Messenger {
    /// Sends one message.
    fn send(&self, notification: &Notification) -> Result<(), notif::Error>;
}

/// Files the items of `<media>/import/ready` into `<media>/library`.
pub struct Importer<'a> {
    /// Folder that contains `import` and `library`.
    pub media: &'a Path,
    /// File that remembers the previous runs.
    pub state: &'a Path,
    /// Where titles are searched.
    pub catalogue: &'a dyn Catalogue,
}

/// What went wrong during a run. The other items were handled normally.
#[derive(Debug, Default)]
pub struct Problems {
    /// Items left where they were, to be tried again at the next run.
    pub failures: Vec<(PathBuf, Error)>,
    /// Messages that could not be sent. The files themselves are filed.
    pub unsent: Vec<notif::Error>,
}

/// What to do with an item.
enum Plan {
    File(Filing),
    Ask {
        kind: Kind,
        name: ParsedName,
        candidates: Vec<Candidate>,
    },
    Refuse(Refusal),
}

/// Every move needed to file an item.
struct Filing {
    title: Candidate,
    videos: Vec<VideoMove>,
    /// Videos already in the library.
    taken: Vec<PathBuf>,
}

struct VideoMove {
    from: PathBuf,
    to: PathBuf,
    episodes: Option<Episodes>,
    subtitles: Vec<(PathBuf, PathBuf)>,
}

impl Importer<'_> {
    /// Describes what `run` would do, one line per move, without changing anything.
    pub fn preview(&self) -> Result<(Vec<String>, Problems), Error> {
        let state = State::load(self.state)?;
        let mut problems = Problems::default();
        let mut lines = Vec::new();
        for item in self.items(&mut problems) {
            let path = match &item {
                Ok(item) => item.path.clone(),
                Err((path, _)) => path.clone(),
            };
            let shown = path.display();
            match self.plan(item, &state) {
                Err(err) => problems.failures.push((path, err)),
                Ok(Plan::Refuse(refusal)) => lines.push(format!("{shown} : {}", refusal.reason())),
                Ok(Plan::Ask { candidates, .. }) => {
                    let titles: Vec<_> = candidates.iter().map(with_year).collect();
                    lines.push(format!(
                        "{shown} : titre à confirmer [{}]",
                        titles.join(", ")
                    ));
                }
                Ok(Plan::File(filing)) => {
                    for video in filing.videos {
                        let subtitles = video.subtitles.into_iter();
                        for (from, to) in subtitles.chain([(video.from, video.to)]) {
                            lines.push(format!("{} -> {}", from.display(), to.display()));
                        }
                    }
                    for path in filing.taken {
                        let reason = Refusal::AlreadyInLibrary.reason();
                        lines.push(format!("{} : {reason}", path.display()));
                    }
                }
            }
        }
        Ok((lines, problems))
    }

    /// Handles every item once. `now`: seconds since 1970.
    ///
    /// An error means that the state could not be read or written: the run stops at once, because
    /// moving files without remembering it would lose track of them.
    pub fn run(&self, messenger: &dyn Messenger, now: u64) -> Result<Problems, Error> {
        let mut state = State::load(self.state)?;
        self.forget_missing(&mut state)?;

        let mut problems = Problems::default();
        for item in self.items(&mut problems) {
            let path = match &item {
                Ok(item) => item.path.clone(),
                Err((path, _)) => path.clone(),
            };
            let messages = match self.plan(item, &state) {
                Ok(Plan::File(filing)) => {
                    self.file(&path, filing, &mut state, now, &mut problems)?
                }
                Ok(Plan::Ask {
                    kind,
                    name,
                    candidates,
                }) => {
                    let pending = Pending {
                        path: PathBuf::new(), // chosen by wait()
                        kind,
                        name,
                        candidates,
                        message_id: None,
                    };
                    self.wait(&path, pending, &mut state, &mut problems)?
                }
                Ok(Plan::Refuse(refusal)) => self.refuse(&path, &refusal, &mut problems),
                Err(err) => {
                    problems.failures.push((path, err));
                    continue;
                }
            };
            // After the moves and the state: a lost message never undoes anything.
            for message in messages {
                if let Err(err) = messenger.send(&message) {
                    problems.unsent.push(err);
                }
            }
        }
        Ok(problems)
    }

    fn import(&self, folder: &str) -> PathBuf {
        self.media.join("import").join(folder)
    }

    /// Everything in `ready`, films first. A folder that cannot be read does not hide the other.
    fn items(&self, problems: &mut Problems) -> Vec<Result<Item, (PathBuf, Refusal)>> {
        let mut items = Vec::new();
        for (kind, name) in [(Kind::Film, "films"), (Kind::Series, "series")] {
            let folder = self.import("ready").join(name);
            match list(&folder, kind) {
                Ok(found) => items.extend(found),
                Err(err) => problems.failures.push((folder, Error::ReadFolder(err))),
            }
        }
        items
    }

    /// The state is saved just before an item moves to `pending`: after a power cut between the
    /// two, the item is still in `ready` and will be handled again.
    fn forget_missing(&self, state: &mut State) -> Result<(), Error> {
        // No folder at all: the disk may not be mounted, so nothing is forgotten.
        if !self.import("pending").is_dir() {
            return Ok(());
        }
        let before = state.pending.len();
        state
            .pending
            .retain(|_, pending| fs::symlink_metadata(&pending.path).is_ok());
        if state.pending.len() != before {
            state.save(self.state)?;
        }
        Ok(())
    }

    /// Decides what to do. Reads the disk and asks the catalogue, but changes nothing.
    fn plan(&self, item: Result<Item, (PathBuf, Refusal)>, state: &State) -> Result<Plan, Error> {
        let item = match item {
            Ok(item) => item,
            Err((_, refusal)) => return Ok(Plan::Refuse(refusal)),
        };
        let name = match item.kind {
            Kind::Film => film_name(&item),
            Kind::Series => match series_name(&item) {
                Ok(name) => name,
                Err(refusal) => return Ok(Plan::Refuse(refusal)),
            },
        };
        let known = match item.kind {
            Kind::Film => None,
            Kind::Series => state.known_series.get(&series_key(&name)),
        };
        let decision = match known {
            Some(series) => Decision::Certain(series.clone()),
            // Nothing to search: only the user can tell.
            None if normalise(&name.title).is_empty() => Decision::Ask(Vec::new()),
            None => decide(
                &name,
                &self.catalogue.search(item.kind, &name.title, name.year)?,
            ),
        };
        match decision {
            Decision::Certain(title) => self.filing(&item, title),
            Decision::Ask(candidates) => Ok(Plan::Ask {
                kind: item.kind,
                name,
                candidates,
            }),
        }
    }

    /// Computes the destination of every file of the item.
    fn filing(&self, item: &Item, title: Candidate) -> Result<Plan, Error> {
        let library = self.media.join("library");
        let mut videos = Vec::new();
        let mut taken = Vec::new();
        let mut planned = BTreeSet::new();

        for from in &item.videos {
            let episodes = parse_episode(&stem(from)).episodes;
            let (to, episodes) = match (item.kind, episodes) {
                (Kind::Film, _) => (film_path(&title, &extension(from)), None),
                (Kind::Series, Some(episodes)) => (
                    episode_path(&title, episodes, &extension(from)),
                    Some(episodes),
                ),
                (Kind::Series, None) => return Ok(Plan::Refuse(Refusal::NoEpisode)),
            };
            let to = library.join(to);

            // The same title with another extension is the same title: `.mkv` and `.mp4`.
            let mut free = planned.insert(to.with_extension(""));
            for other in VIDEOS {
                let other = to.with_extension(other);
                free &= is_free(from, &other).map_err(|source| Error::Move {
                    path: from.clone(),
                    source,
                })?;
            }
            if !free {
                taken.push(from.clone());
                continue;
            }

            let subtitles = item
                .subtitles
                .iter()
                .filter(|path| {
                    item.kind == Kind::Film || parse_episode(&stem(path)).episodes == episodes
                })
                .map(|path| {
                    // Only what follows the name of the video: a title can contain "French".
                    let name = stem(path);
                    let ending = name.strip_prefix(&stem(from)).unwrap_or(&name);
                    let (language, forced) = subtitle_kind(ending);
                    let to = subtitle_path(&to, language, forced, &extension(path));
                    (path.clone(), to)
                })
                .collect();
            videos.push(VideoMove {
                from: from.clone(),
                to,
                episodes,
                subtitles,
            });
        }
        if videos.is_empty() {
            return Ok(Plan::Refuse(Refusal::AlreadyInLibrary));
        }
        Ok(Plan::File(Filing {
            title,
            videos,
            taken,
        }))
    }

    /// Moves the files of an item to the library, then puts aside what remains of its folder.
    fn file(
        &self,
        item: &Path,
        filing: Filing,
        state: &mut State,
        now: u64,
        problems: &mut Problems,
    ) -> Result<Vec<Notification>, Error> {
        let mut filed = Vec::new();
        let mut failure = None;
        for video in filing.videos {
            if let Err(err) = move_video(&video) {
                failure = Some(err);
                break;
            }
            filed.push(video.episodes);
            state.imported.push(Imported {
                path: video.to,
                // Only episodes have a number.
                kind: match video.episodes {
                    Some(_) => Kind::Series,
                    None => Kind::Film,
                },
                tmdb_id: filing.title.id,
                date: now,
            });
        }

        let mut messages = Vec::new();
        if !filed.is_empty() {
            state.save(self.state)?;
            messages.push(added(&filing.title, &filed));
        }
        if let Some(err) = failure {
            // The rest stays in `ready` for the next run.
            problems.failures.push((item.to_owned(), err));
            return Ok(messages);
        }

        for path in &filing.taken {
            messages.push(refused(path, &Refusal::AlreadyInLibrary));
        }
        // A single file is already gone; a folder may still contain harmless files.
        remove_empty_folders(item);
        if fs::symlink_metadata(item).is_ok()
            && let Err(err) = set_aside(item, &self.import("rejected"))
        {
            problems.failures.push((item.to_owned(), err));
        }
        Ok(messages)
    }

    /// Moves an item to `pending`, until the user answers.
    fn wait(
        &self,
        item: &Path,
        mut pending: Pending,
        state: &mut State,
        problems: &mut Problems,
    ) -> Result<Vec<Notification>, Error> {
        let path = match free_path(item, &self.import("pending")) {
            Ok(path) => path,
            Err(err) => {
                problems.failures.push((item.to_owned(), err));
                return Ok(Vec::new());
            }
        };
        pending.path = path.clone();

        // Saved before the move, see forget_missing().
        state.pending.retain(|_, other| other.path != path);
        let question = state.next_question;
        state.next_question += 1;
        state.pending.insert(question, pending);
        state.save(self.state)?;

        if let Err(err) = place(item, &path) {
            problems.failures.push((item.to_owned(), err));
            state.pending.remove(&question);
            state.save(self.state)?;
            return Ok(Vec::new());
        }
        Ok(vec![
            Notification::new("Titre à confirmer", shown_name(item))
                .with_priority(Priority::Warning),
        ])
    }

    fn refuse(&self, item: &Path, refusal: &Refusal, problems: &mut Problems) -> Vec<Notification> {
        match set_aside(item, &self.import("rejected")) {
            Ok(_) => vec![refused(item, refusal)],
            Err(err) => {
                problems.failures.push((item.to_owned(), err));
                Vec::new()
            }
        }
    }
}

/// Subtitles first: if the run stops in between, the video is still in `ready` and the next run
/// finishes the work.
fn move_video(video: &VideoMove) -> Result<(), Error> {
    for (from, to) in &video.subtitles {
        match move_file(from, to) {
            // Two subtitles for the same language: the second one is put aside with the rest.
            Ok(()) | Err(Error::AlreadyExists(_)) => {}
            Err(err) => return Err(err),
        }
    }
    move_file(&video.from, &video.to)
}

/// Removes the folder if it contains nothing but empty folders.
fn remove_empty_folders(folder: &Path) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            remove_empty_folders(&entry.path());
        }
    }
    // remove_dir refuses to remove a folder that still contains something: exactly what we need.
    let _ = fs::remove_dir(folder);
}

/// The name of the item, or the one of its video when only that one gives the year.
fn film_name(item: &Item) -> ParsedName {
    let from_video = item.videos.first().map(|video| parse_film(&stem(video)));
    match from_video {
        // A single file: the item is the video.
        Some(name) if item.videos.first() == Some(&item.path) => name,
        Some(name) if name.year.is_some() && parse_film(&shown_name(&item.path)).year.is_none() => {
            name
        }
        _ => parse_film(&shown_name(&item.path)), // the dots of a folder are not an extension
    }
}

/// The name written on every episode. They must all agree.
fn series_name(item: &Item) -> Result<ParsedName, Refusal> {
    let mut series: Option<ParsedName> = None;
    for video in &item.videos {
        let name = parse_episode(&stem(video));
        if name.episodes.is_none() {
            return Err(Refusal::NoEpisode);
        }
        match &series {
            Some(first) if normalise(&first.title) != normalise(&name.title) => {
                return Err(Refusal::SeveralSeries);
            }
            Some(_) => {}
            None => series = Some(name),
        }
    }
    series.ok_or(Refusal::NoVideo)
}

/// The year is part of the key: two versions of a series can share their title.
fn series_key(name: &ParsedName) -> String {
    match name.year {
        Some(year) => format!("{} {year}", normalise(&name.title)),
        None => normalise(&name.title),
    }
}

fn added(title: &Candidate, filed: &[Option<Episodes>]) -> Notification {
    // flatten() skips the None: a film has no episode.
    let episodes: Vec<_> = filed.iter().flatten().map(Episodes::to_string).collect();
    if episodes.is_empty() {
        Notification::new("Film ajouté", with_year(title))
    } else {
        let text = format!("{} : {}", title.title, episodes.join(", "));
        Notification::new("Épisodes ajoutés", text)
    }
}

fn refused(path: &Path, refusal: &Refusal) -> Notification {
    let text = format!("{}\n{}", shown_name(path), refusal.reason());
    Notification::new("Fichier refusé", text).with_priority(Priority::Warning)
}

fn with_year(title: &Candidate) -> String {
    match title.year {
        Some(year) => format!("{} ({year})", title.title),
        None => title.title.clone(),
    }
}

/// Last part of the path. Refused names may contain anything: control characters are replaced.
fn shown_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .replace(char::is_control, "?")
}

fn stem(path: &Path) -> String {
    let stem = path.file_stem().unwrap_or_default();
    stem.to_string_lossy().into_owned()
}

fn extension(path: &Path) -> String {
    let extension = path.extension().unwrap_or_default();
    extension.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use tempfile::TempDir;

    use super::*;

    const NOW: u64 = 1_700_000_000;
    const MATRIX: &str = "library/films/Matrix (1999) [tmdbid-603]/Matrix (1999) [tmdbid-603]";
    const DARK: &str = "library/series/Dark (2017) [tmdbid-70523]/Season 01/Dark";

    fn candidate(id: u64, title: &str, year: u16) -> Candidate {
        Candidate {
            id,
            title: title.to_owned(),
            original_title: title.to_owned(),
            year: Some(year),
        }
    }

    /// Finds the titles that start with the searched text; fails for "panne".
    struct FakeCatalogue {
        searches: RefCell<Vec<String>>,
    }

    impl Catalogue for FakeCatalogue {
        fn search(
            &self,
            _kind: Kind,
            title: &str,
            _year: Option<u16>,
        ) -> Result<Vec<Candidate>, Error> {
            let title = normalise(title);
            self.searches.borrow_mut().push(title.clone());
            if title == "panne" {
                return Err(Error::Rejected {
                    status: 500,
                    message: "oops".to_owned(),
                });
            }
            let known = [
                candidate(603, "Matrix", 1999),
                candidate(604, "Matrix Reloaded", 2003),
                candidate(70523, "Dark", 2017),
            ];
            Ok(known
                .into_iter()
                .filter(|known| normalise(&known.title).starts_with(&title))
                .collect())
        }
    }

    #[derive(Default)]
    struct FakeMessenger {
        sent: RefCell<Vec<Notification>>,
        broken: Cell<bool>,
    }

    impl Messenger for FakeMessenger {
        fn send(&self, notification: &Notification) -> Result<(), notif::Error> {
            if self.broken.get() {
                return Err(notif::Error::MissingSetting("TEST"));
            }
            self.sent.borrow_mut().push(notification.clone());
            Ok(())
        }
    }

    /// A temporary media folder, with everything needed to run an import.
    struct Media {
        dir: TempDir,
        catalogue: FakeCatalogue,
        messenger: FakeMessenger,
    }

    impl Media {
        /// The content of each file is its own name, to recognise it after a move.
        fn new(ready: &[&str]) -> Self {
            let media = Self {
                dir: tempfile::tempdir().unwrap(),
                catalogue: FakeCatalogue {
                    searches: RefCell::default(),
                },
                messenger: FakeMessenger::default(),
            };
            for folder in ["films", "series"] {
                fs::create_dir_all(media.path("import/ready").join(folder)).unwrap();
            }
            for file in ready {
                media.write(&format!("import/ready/{file}"));
            }
            media
        }

        fn path(&self, relative: &str) -> PathBuf {
            self.dir.path().join(relative)
        }

        fn write(&self, relative: &str) {
            let path = self.path(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, path.file_name().unwrap().to_str().unwrap()).unwrap();
        }

        fn import<T>(&self, work: impl FnOnce(&Importer) -> Result<T, Error>) -> Result<T, Error> {
            work(&Importer {
                media: self.dir.path(),
                state: &self.path("state.json"),
                catalogue: &self.catalogue,
            })
        }

        fn run(&self) -> Problems {
            self.import(|importer| importer.run(&self.messenger, NOW))
                .unwrap()
        }

        fn preview(&self) -> (Vec<String>, Problems) {
            self.import(|importer| importer.preview()).unwrap()
        }

        /// Runs without any problem.
        #[track_caller]
        fn run_ok(&self) {
            let problems = self.run();
            assert!(problems.failures.is_empty(), "{problems:?}");
            assert!(problems.unsent.is_empty(), "{problems:?}");
        }

        fn state(&self) -> State {
            State::load(&self.path("state.json")).unwrap()
        }

        /// Every file of the media folder, except the state, sorted.
        fn files(&self) -> Vec<String> {
            fn walk(folder: &Path, root: &Path, found: &mut Vec<String>) {
                for entry in fs::read_dir(folder).unwrap() {
                    let path = entry.unwrap().path();
                    if path.is_dir() {
                        walk(&path, root, found);
                    } else if !path.ends_with("state.json") {
                        let path = path.strip_prefix(root).unwrap();
                        found.push(path.to_str().unwrap().replace('\\', "/"));
                    }
                }
            }
            let mut found = Vec::new();
            walk(self.dir.path(), self.dir.path(), &mut found);
            found.sort();
            found
        }

        fn read(&self, relative: &str) -> String {
            fs::read_to_string(self.path(relative)).unwrap()
        }

        fn messages(&self) -> Vec<(Priority, String, String)> {
            let sent = self.messenger.sent.borrow();
            sent.iter()
                .map(|n| (n.priority, n.title.clone(), n.message.clone()))
                .collect()
        }
    }

    fn message(priority: Priority, title: &str, text: &str) -> (Priority, String, String) {
        (priority, title.to_owned(), text.to_owned())
    }

    #[test]
    fn certain_film_with_its_subtitles() {
        let media = Media::new(&[
            "films/The.Matrix/matrix.1999.1080p.MKV",
            "films/The.Matrix/matrix.1999.1080p.fr.srt",
            "films/The.Matrix/Subs/english.forced.srt",
        ]);
        media.run_ok();
        assert_eq!(
            media.files(),
            [
                format!("{MATRIX}.en.forced.srt"),
                format!("{MATRIX}.fr.srt"),
                format!("{MATRIX}.mkv"),
            ]
        );
        assert_eq!(
            media.messages(),
            [message(Priority::Info, "Film ajouté", "Matrix (1999)")]
        );
        assert_eq!(
            media.state().imported,
            [Imported {
                path: media.path(&format!("{MATRIX}.mkv")),
                kind: Kind::Film,
                tmdb_id: 603,
                date: NOW,
            }]
        );
        assert!(!media.path("import/ready/films/The.Matrix").exists());
    }

    #[test]
    fn year_of_the_folder_comes_first() {
        let media = Media::new(&["films/Matrix.(1999)/abc.2010.mkv"]);
        media.run_ok();
        assert_eq!(media.files(), [format!("{MATRIX}.mkv")]);
    }

    #[test]
    fn language_is_not_read_in_the_title() {
        let media = Media::new(&[
            "films/m/Matrix.1999.French.mkv",
            "films/m/Matrix.1999.French.srt",
        ]);
        media.run_ok();
        assert_eq!(
            media.files(),
            [format!("{MATRIX}.mkv"), format!("{MATRIX}.srt")]
        );
    }

    #[test]
    fn harmless_files_and_second_subtitles_are_put_aside() {
        let media = Media::new(&[
            "films/Matrix.1999/a.mkv",
            "films/Matrix.1999/a.fr.srt",
            "films/Matrix.1999/b.vf.srt",
            "films/Matrix.1999/info/a.nfo",
        ]);
        fs::create_dir(media.path("import/ready/films/Matrix.1999/empty")).unwrap();
        media.run_ok();
        assert_eq!(
            media.files(),
            [
                "import/rejected/Matrix.1999/b.vf.srt".to_owned(),
                "import/rejected/Matrix.1999/info/a.nfo".to_owned(),
                format!("{MATRIX}.fr.srt"),
                format!("{MATRIX}.mkv"),
            ]
        );
        assert!(!media.path("import/rejected/Matrix.1999/empty").exists());
        assert_eq!(media.messages().len(), 1); // no message about the rest
    }

    #[test]
    fn preview_changes_nothing() {
        let ready = [
            "films/Matrix.1999.mkv",
            "films/matrix.mkv",
            "films/setup.exe",
            "series/Dark.2017.S01E01.mkv",
        ];
        let media = Media::new(&ready);
        let (lines, problems) = media.preview();
        assert!(problems.failures.is_empty());

        // Windows mixes `/` and `\\` in the paths of the tests.
        let root = media.dir.path().display().to_string().replace('\\', "/");
        let lines: Vec<_> = lines
            .iter()
            .map(|line| line.replace('\\', "/").replace(&format!("{root}/"), ""))
            .collect();
        assert_eq!(
            lines,
            [
                format!("import/ready/films/Matrix.1999.mkv -> {MATRIX}.mkv"),
                "import/ready/films/matrix.mkv : titre à confirmer \
                 [Matrix (1999), Matrix Reloaded (2003)]"
                    .to_owned(),
                "import/ready/films/setup.exe : contient un fichier non autorisé : setup.exe"
                    .to_owned(),
                format!("import/ready/series/Dark.2017.S01E01.mkv -> {DARK} S01E01.mkv"),
            ]
        );

        assert_eq!(media.files().len(), ready.len());
        assert!(!media.path("state.json").exists());
        assert!(!media.path("library").exists());
        assert!(media.messages().is_empty());
    }

    #[test]
    fn preview_shows_subtitles_and_taken_videos() {
        let media = Media::new(&[
            "series/d/Dark.2017.S01E01.mkv",
            "series/d/Dark.2017.S01E01.srt",
            "series/d/Dark.2017.S01E02.mkv",
        ]);
        media.write(&format!("{DARK} S01E02.mkv"));
        let (lines, _) = media.preview();
        assert_eq!(lines.len(), 3);
        assert!(lines[0].contains(".srt -> "));
        assert!(lines[1].contains(".mkv -> "));
        assert!(lines[2].ends_with("S01E02.mkv : déjà dans la bibliothèque"));
    }

    #[test]
    fn doubtful_film_waits() {
        let media = Media::new(&["films/matrix.mkv"]);
        media.run_ok();
        assert_eq!(media.files(), ["import/pending/matrix.mkv"]);
        let state = media.state();
        assert_eq!(state.next_question, 1);
        assert_eq!(
            state.pending[&0],
            Pending {
                path: media.path("import").join("pending").join("matrix.mkv"),
                kind: Kind::Film,
                name: parse_film("matrix"),
                candidates: vec![
                    candidate(603, "Matrix", 1999),
                    candidate(604, "Matrix Reloaded", 2003)
                ],
                message_id: None,
            }
        );
        assert_eq!(
            media.messages(),
            [message(
                Priority::Warning,
                "Titre à confirmer",
                "matrix.mkv"
            )]
        );
    }

    #[test]
    fn two_items_with_the_same_name_can_wait() {
        let media = Media::new(&["films/matrix.mkv"]);
        media.run_ok();
        media.write("import/ready/films/matrix.mkv");
        media.run_ok();
        let paths: Vec<_> = media
            .state()
            .pending
            .into_iter()
            .map(|(question, pending)| (question, shown_name(&pending.path)))
            .collect();
        assert_eq!(
            paths,
            [
                (0, "matrix.mkv".to_owned()),
                (1, "matrix (2).mkv".to_owned())
            ]
        );
    }

    #[test]
    fn doubtful_series_waits_as_a_series() {
        let media = Media::new(&["series/Unknown/Unknown.S01E01.mkv"]);
        media.run_ok();
        assert_eq!(media.state().pending[&0].kind, Kind::Series);
        assert_eq!(media.files(), ["import/pending/Unknown/Unknown.S01E01.mkv"]);
    }

    #[test]
    fn name_without_letters_is_not_searched() {
        let media = Media::new(&["films/---.mkv"]);
        media.run_ok();
        assert!(media.catalogue.searches.borrow().is_empty());
        assert!(media.state().pending[&0].candidates.is_empty());
    }

    #[test]
    fn episodes_of_a_folder_give_one_message() {
        let media = Media::new(&[
            "series/Dark/Dark.2017.S01E01.mkv",
            "series/Dark/Dark.2017.S01E01.fr.srt",
            "series/Dark/Dark.2017.S01E02-E03.mkv",
        ]);
        media.run_ok();
        assert_eq!(
            media.files(),
            [
                format!("{DARK} S01E01.fr.srt"),
                format!("{DARK} S01E01.mkv"),
                format!("{DARK} S01E02-E03.mkv"),
            ]
        );
        assert_eq!(
            media.messages(),
            [message(
                Priority::Info,
                "Épisodes ajoutés",
                "Dark : S01E01, S01E02-E03"
            )]
        );
        assert_eq!(media.state().imported[1].kind, Kind::Series);
        assert_eq!(media.catalogue.searches.borrow().len(), 1);
    }

    #[test]
    fn series_already_chosen_is_not_searched_again() {
        let media = Media::new(&["series/Foo.S01E01.mkv", "series/Foo.2005.S01E01.mkv"]);
        let state = State {
            known_series: [("foo".to_owned(), candidate(70523, "Dark", 2017))].into(),
            ..State::default()
        };
        state.save(&media.path("state.json")).unwrap();
        media.run_ok();
        // Another year is another series.
        assert_eq!(
            media.files(),
            [
                "import/pending/Foo.2005.S01E01.mkv".to_owned(),
                format!("{DARK} S01E01.mkv")
            ]
        );
        assert_eq!(*media.catalogue.searches.borrow(), ["foo"]);
    }

    #[test]
    fn unusable_series_are_refused() {
        for (files, reason) in [
            (
                ["series/x/Dark.S01E01.mkv", "series/x/Other.S01E01.mkv"],
                "contient plusieurs séries",
            ),
            (
                ["series/x/Dark.S01E01.mkv", "series/x/Dark.Bonus.mkv"],
                "numéro de saison ou d'épisode introuvable",
            ),
        ] {
            let media = Media::new(&files);
            media.run_ok();
            assert!(media.path("import/rejected/x").is_dir());
            assert_eq!(
                media.messages(),
                [message(
                    Priority::Warning,
                    "Fichier refusé",
                    &format!("x\n{reason}")
                )]
            );
        }
    }

    #[test]
    fn film_already_in_the_library_is_refused() {
        // Even with another extension.
        for extension in ["mkv", "mp4"] {
            let media = Media::new(&["films/Matrix.1999.mkv"]);
            let old = format!("{MATRIX}.{extension}");
            media.write(&old);
            let content = media.read(&old);
            media.run_ok();
            assert_eq!(
                media.files(),
                ["import/rejected/Matrix.1999.mkv".to_owned(), old.clone()]
            );
            assert_eq!(media.read(&old), content);
            assert_eq!(
                media.messages(),
                [message(
                    Priority::Warning,
                    "Fichier refusé",
                    "Matrix.1999.mkv\ndéjà dans la bibliothèque"
                )]
            );
        }
    }

    #[test]
    fn only_the_missing_episodes_are_added() {
        let media = Media::new(&[
            "series/Dark/Dark.2017.S01E01.mkv",
            "series/Dark/Dark.2017.S01E02.mkv",
            "series/Dark/Dark.2017.S01E02.PROPER.mkv",
        ]);
        media.write(&format!("{DARK} S01E01.mkv"));
        media.run_ok();
        assert_eq!(
            media.files(),
            [
                "import/rejected/Dark/Dark.2017.S01E01.mkv".to_owned(),
                "import/rejected/Dark/Dark.2017.S01E02.mkv".to_owned(),
                format!("{DARK} S01E01.mkv"),
                format!("{DARK} S01E02.mkv"),
            ]
        );
        let titles: Vec<_> = media.messages().into_iter().map(|(_, t, _)| t).collect();
        assert_eq!(
            titles,
            ["Épisodes ajoutés", "Fichier refusé", "Fichier refusé"]
        );
    }

    #[test]
    fn program_is_refused_without_any_search() {
        let media = Media::new(&["films/Matrix.1999/a.mkv", "films/Matrix.1999/setup.exe"]);
        media.run_ok();
        assert_eq!(
            media.files(),
            [
                "import/rejected/Matrix.1999/a.mkv",
                "import/rejected/Matrix.1999/setup.exe"
            ]
        );
        assert!(media.catalogue.searches.borrow().is_empty());
        assert_eq!(
            media.messages(),
            [message(
                Priority::Warning,
                "Fichier refusé",
                "Matrix.1999\ncontient un fichier non autorisé : setup.exe"
            )]
        );
    }

    #[test]
    fn failed_search_leaves_the_item_and_continues() {
        let media = Media::new(&["films/panne.mkv", "series/Dark.2017.S01E01.mkv"]);
        let problems = media.run();
        assert_eq!(problems.failures.len(), 1);
        assert!(problems.failures[0].0.ends_with("panne.mkv"));
        assert_eq!(
            media.files(),
            [
                "import/ready/films/panne.mkv".to_owned(),
                format!("{DARK} S01E01.mkv")
            ]
        );
        assert_eq!(media.messages().len(), 1);

        let (_, problems) = media.preview();
        assert_eq!(problems.failures.len(), 1);
    }

    #[test]
    fn missing_folder_does_not_hide_the_other() {
        let media = Media::new(&["series/Dark.2017.S01E01.mkv"]);
        fs::remove_dir(media.path("import/ready/films")).unwrap();
        let problems = media.run();
        assert!(matches!(problems.failures[..], [(_, Error::ReadFolder(_))]));
        assert_eq!(media.files(), [format!("{DARK} S01E01.mkv")]);
    }

    #[test]
    fn unsent_message_does_not_undo_the_move() {
        let media = Media::new(&["films/Matrix.1999.mkv"]);
        media.messenger.broken.set(true);
        let problems = media.run();
        assert!(problems.failures.is_empty());
        assert_eq!(problems.unsent.len(), 1);
        assert_eq!(media.files(), [format!("{MATRIX}.mkv")]);
    }

    #[test]
    fn second_run_does_nothing() {
        let media = Media::new(&["films/Matrix.1999.mkv", "films/matrix.mkv", "films/a.exe"]);
        media.run_ok();
        let (files, state, messages) = (media.files(), media.state(), media.messages());
        media.run_ok();
        assert_eq!(media.files(), files);
        assert_eq!(media.state(), state);
        assert_eq!(media.messages(), messages);
    }

    #[test]
    fn run_interrupted_after_the_subtitles_is_finished() {
        let media = Media::new(&["films/Matrix.1999/a.mkv"]);
        media.write(&format!("{MATRIX}.fr.srt"));
        media.run_ok();
        assert_eq!(
            media.files(),
            [format!("{MATRIX}.fr.srt"), format!("{MATRIX}.mkv")]
        );
    }

    #[test]
    fn failed_move_leaves_the_item() {
        let media = Media::new(&["films/Matrix.1999.mkv", "films/matrix.mkv", "films/a.exe"]);
        // Files instead of folders: nothing can be created inside.
        fs::write(media.path("library"), "").unwrap();
        fs::write(media.path("import/pending"), "").unwrap();
        fs::write(media.path("import/rejected"), "").unwrap();
        let problems = media.run();
        assert_eq!(problems.failures.len(), 3);
        assert_eq!(
            fs::read_dir(media.path("import/ready/films"))
                .unwrap()
                .count(),
            3
        );
        assert!(media.messages().is_empty());
        assert!(media.state().pending.is_empty());
        assert!(media.state().imported.is_empty());
    }

    #[test]
    fn waiting_items_that_disappeared_are_forgotten() {
        let media = Media::new(&["films/matrix.mkv"]);
        media.run_ok();
        fs::remove_file(media.path("import/pending/matrix.mkv")).unwrap();
        media.run_ok();
        assert!(media.state().pending.is_empty());
    }

    #[test]
    fn nothing_is_forgotten_when_the_disk_is_absent() {
        let media = Media::new(&["films/matrix.mkv"]);
        media.run_ok();
        fs::remove_dir_all(media.path("import/pending")).unwrap();
        media.run_ok();
        assert_eq!(media.state().pending.len(), 1);
    }

    #[test]
    fn unusable_state_stops_before_any_move() {
        let media = Media::new(&["films/Matrix.1999.mkv"]);
        fs::write(media.path("state.json"), "not json").unwrap();
        let result = media.import(|importer| importer.run(&media.messenger, NOW));
        assert!(matches!(result, Err(Error::ParseState { .. })));
        assert_eq!(media.files(), ["import/ready/films/Matrix.1999.mkv"]);
    }

    #[cfg(unix)]
    #[test]
    fn run_interrupted_in_the_middle_of_a_move_is_finished() {
        let media = Media::new(&["films/Matrix.1999.mkv", "films/matrix.mkv"]);
        // Both files already have their second name.
        for (from, to) in [
            ("Matrix.1999.mkv", format!("{MATRIX}.mkv")),
            ("matrix.mkv", "import/pending/matrix.mkv".to_owned()),
        ] {
            let to = media.path(&to);
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::hard_link(media.path("import/ready/films").join(from), to).unwrap();
        }
        media.run_ok();
        assert_eq!(
            media.files(),
            [
                "import/pending/matrix.mkv".to_owned(),
                format!("{MATRIX}.mkv")
            ]
        );
        assert_eq!(media.state().pending.len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_names_are_shown_without_control_characters() {
        let media = Media::new(&["films/line\nbreak.mkv"]);
        media.run_ok();
        assert_eq!(
            media.messages()[0].2,
            "line?break.mkv\ncontient un nom de fichier invalide"
        );
    }
}
