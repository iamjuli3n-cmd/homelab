use std::path::{Path, PathBuf};
use std::{fs, io};

use crate::Kind;

/// Extensions of the videos.
pub(crate) const VIDEOS: &[&str] = &["mkv", "mp4", "m4v", "avi", "ts", "mov", "webm"];
const SUBTITLES: &[&str] = &["srt", "ass", "ssa", "vtt", "sub", "idx"];
/// Harmless files that often come with a video.
const IGNORED: &[&str] = &["nfo", "txt", "jpg", "jpeg", "png"];

/// Levels of folders accepted in an item, its own folder included.
const MAX_LEVELS: usize = 3;

/// A finished file, or a folder and everything in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// The file or the folder itself.
    pub path: PathBuf,
    /// Film or series.
    pub kind: Kind,
    /// Videos to file, sorted. Never empty; exactly one for a film.
    pub videos: Vec<PathBuf>,
    /// Subtitles, sorted.
    pub subtitles: Vec<PathBuf>,
}

/// Why an item is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// It is, or contains, a symbolic link.
    Link,
    /// It contains something else than videos, subtitles and harmless files. Holds its name.
    ForbiddenFile(String),
    /// Nothing to file.
    NoVideo,
    /// A film must have a single video.
    SeveralFilms,
    /// Too many folders inside each other.
    TooDeep,
    /// A name is not valid text, or contains control characters.
    InvalidName,
    /// The episodes do not all belong to the same series.
    SeveralSeries,
    /// A video has no season and episode number.
    NoEpisode,
    /// The library already has this film or this episode.
    AlreadyInLibrary,
}

impl Refusal {
    /// Explanation for the user, in French.
    pub fn reason(&self) -> String {
        let reason = match self {
            Self::Link => "contient un lien symbolique",
            Self::ForbiddenFile(name) => {
                return format!("contient un fichier non autorisé : {name}");
            }
            Self::NoVideo => "aucune vidéo trouvée",
            Self::SeveralFilms => "contient plusieurs films",
            Self::TooDeep => "contient trop de dossiers imbriqués",
            Self::InvalidName => "contient un nom de fichier invalide",
            Self::SeveralSeries => "contient plusieurs séries",
            Self::NoEpisode => "numéro de saison ou d'épisode introuvable",
            Self::AlreadyInLibrary => "déjà dans la bibliothèque",
        };
        reason.to_owned()
    }
}

/// Why the inspection of an item stopped.
enum Stop {
    Refused(Refusal),
    Disk(io::Error),
}

// These two let `?` turn either error into a Stop.
impl From<Refusal> for Stop {
    fn from(refusal: Refusal) -> Self {
        Self::Refused(refusal)
    }
}

impl From<io::Error> for Stop {
    fn from(err: io::Error) -> Self {
        Self::Disk(err)
    }
}

/// Lists the items of a folder, sorted by name. Only names are read, never the content of a file.
/// A refused item comes as an error, with its path.
pub fn list(folder: &Path, kind: Kind) -> io::Result<Vec<Result<Item, (PathBuf, Refusal)>>> {
    let mut items = Vec::new();
    for path in children(folder)? {
        let item = inspect_path(&path, kind)?;
        items.push(item.map_err(|refusal| (path, refusal)));
    }
    Ok(items)
}

/// Looks at a single item.
pub(crate) fn inspect_path(path: &Path, kind: Kind) -> io::Result<Result<Item, Refusal>> {
    match inspect_item(path, kind) {
        Ok(item) => Ok(Ok(item)),
        Err(Stop::Refused(refusal)) => Ok(Err(refusal)),
        Err(Stop::Disk(err)) => Err(err),
    }
}

fn inspect_item(path: &Path, kind: Kind) -> Result<Item, Stop> {
    let mut item = Item {
        path: path.to_owned(),
        kind,
        videos: Vec::new(),
        subtitles: Vec::new(),
    };
    inspect(path, 1, &mut item)?;
    match (kind, item.videos.len()) {
        (_, 0) => Err(Refusal::NoVideo.into()),
        (Kind::Film, 2..) => Err(Refusal::SeveralFilms.into()),
        _ => Ok(item),
    }
}

/// Adds a file to the item, or everything a folder contains. `level`: 1 for the item itself.
fn inspect(path: &Path, level: usize, item: &mut Item) -> Result<(), Stop> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.contains(char::is_control))
        .ok_or(Refusal::InvalidName)?;

    // Unlike metadata(), symlink_metadata() describes the link itself and never follows it.
    let file_type = fs::symlink_metadata(path)?.file_type();
    if file_type.is_symlink() {
        return Err(Refusal::Link.into());
    }
    if file_type.is_dir() {
        if level > MAX_LEVELS {
            return Err(Refusal::TooDeep.into());
        }
        for child in children(path)? {
            inspect(&child, level + 1, item)?;
        }
        return Ok(());
    }

    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_lowercase();
    let is_in = |list: &[&str]| list.contains(&extension.as_str());
    // Sockets, pipes and devices are neither folders nor regular files.
    if !file_type.is_file() {
        return Err(Refusal::ForbiddenFile(name.to_owned()).into());
    }
    if is_in(VIDEOS) {
        if !is_sample(name) {
            item.videos.push(path.to_owned());
        }
    } else if is_in(SUBTITLES) {
        item.subtitles.push(path.to_owned());
    } else if !is_in(IGNORED) {
        return Err(Refusal::ForbiddenFile(name.to_owned()).into());
    }
    Ok(())
}

/// Short extract delivered next to the film.
fn is_sample(name: &str) -> bool {
    name.split(|c: char| !c.is_alphanumeric())
        .any(|word| word.eq_ignore_ascii_case("sample"))
}

fn children(folder: &Path) -> io::Result<Vec<PathBuf>> {
    // Collecting into a Result stops at the first error.
    let mut paths = fs::read_dir(folder)?
        .map(|entry| Ok(entry?.path()))
        .collect::<io::Result<Vec<_>>>()?;
    paths.sort();
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    /// Creates empty files, with their folders.
    fn folder_with(files: &[&str]) -> TempDir {
        let dir = tempfile::tempdir().unwrap();
        for file in files {
            let path = dir.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
        }
        dir
    }

    /// Lists a folder that contains exactly one item.
    #[track_caller]
    fn single(dir: &TempDir, kind: Kind) -> Result<Item, Refusal> {
        let mut items = list(dir.path(), kind).unwrap();
        assert_eq!(items.len(), 1);
        items.remove(0).map_err(|(path, refusal)| {
            assert_eq!(path.parent(), Some(dir.path()));
            refusal
        })
    }

    #[track_caller]
    fn refused(files: &[&str], expected: Refusal) {
        assert_eq!(single(&folder_with(files), Kind::Film), Err(expected));
    }

    #[test]
    fn single_file() {
        let dir = folder_with(&["Matrix.1999.MKV"]);
        let path = dir.path().join("Matrix.1999.MKV");
        assert_eq!(
            single(&dir, Kind::Film),
            Ok(Item {
                path: path.clone(),
                kind: Kind::Film,
                videos: vec![path],
                subtitles: vec![],
            })
        );
    }

    #[test]
    fn folder_with_subtitles_and_harmless_files() {
        let dir = folder_with(&[
            "Matrix/matrix.mkv",
            "Matrix/matrix.fr.srt",
            "Matrix/Subs/matrix.en.ass",
            "Matrix/matrix.nfo",
            "Matrix/poster.JPG",
        ]);
        let item = single(&dir, Kind::Film).unwrap();
        let folder = dir.path().join("Matrix");
        assert_eq!(item.path, folder);
        assert_eq!(item.videos, [folder.join("matrix.mkv")]);
        assert_eq!(
            item.subtitles,
            [
                folder.join("Subs").join("matrix.en.ass"),
                folder.join("matrix.fr.srt"),
            ]
        );
    }

    #[test]
    fn samples_are_ignored() {
        let dir = folder_with(&["Matrix/matrix.mkv", "Matrix/Sample/matrix-Sample.mkv"]);
        assert_eq!(single(&dir, Kind::Film).unwrap().videos.len(), 1);
        refused(&["Matrix/sample.mkv"], Refusal::NoVideo);
        // Only the whole word counts.
        let dir = folder_with(&["Resampled.mkv"]);
        assert!(single(&dir, Kind::Film).is_ok());
    }

    #[test]
    fn several_videos() {
        refused(&["Films/a.mkv", "Films/b.mkv"], Refusal::SeveralFilms);

        let files: Vec<_> = (1..=10)
            .rev()
            .map(|n| format!("Dark/Dark.S01E{n:02}.mkv"))
            .collect();
        let files: Vec<_> = files.iter().map(String::as_str).collect();
        let dir = folder_with(&files);
        let item = single(&dir, Kind::Series).unwrap();
        assert_eq!(item.kind, Kind::Series);
        assert_eq!(item.videos.len(), 10);
        assert!(item.videos.is_sorted());
    }

    #[test]
    fn one_forbidden_file_refuses_the_whole_item() {
        for name in ["setup.exe", "film.zip", "README", "film.mkv.exe", ".hidden"] {
            refused(
                &["Matrix/matrix.mkv", &format!("Matrix/{name}")],
                Refusal::ForbiddenFile(name.to_owned()),
            );
        }
    }

    #[test]
    fn nothing_to_file() {
        refused(&["Matrix/matrix.nfo"], Refusal::NoVideo);
        refused(&["matrix.srt"], Refusal::NoVideo);
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("Empty")).unwrap();
        assert_eq!(single(&dir, Kind::Series), Err(Refusal::NoVideo));
    }

    #[test]
    fn three_levels_of_folders_at_most() {
        let dir = folder_with(&["1/2/3/film.mkv"]);
        assert!(single(&dir, Kind::Film).is_ok());
        refused(&["1/2/3/4/film.mkv"], Refusal::TooDeep);
    }

    #[test]
    fn unusual_names_are_accepted() {
        let names = ["-rf.mkv", "L'été à la mer.mkv", "a  b $(x) ;.mkv"];
        let dir = folder_with(&names);
        let items = list(dir.path(), Kind::Film).unwrap();
        assert_eq!(items.len(), 3);
        assert!(items.iter().all(Result::is_ok));
    }

    #[test]
    fn items_are_sorted_and_a_refusal_does_not_stop_the_list() {
        let dir = folder_with(&["c.mkv", "a.mkv", "b.exe"]);
        let items = list(dir.path(), Kind::Film).unwrap();
        assert_eq!(items[0].as_ref().unwrap().path, dir.path().join("a.mkv"));
        assert_eq!(
            items[1],
            Err((
                dir.path().join("b.exe"),
                Refusal::ForbiddenFile("b.exe".to_owned())
            ))
        );
        assert_eq!(items[2].as_ref().unwrap().path, dir.path().join("c.mkv"));
    }

    #[test]
    fn missing_folder_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(list(&dir.path().join("absent"), Kind::Film).is_err());
    }

    #[cfg(unix)]
    mod unix {
        use super::*;
        use std::os::unix::{ffi::OsStrExt, fs::symlink, net::UnixListener};

        #[test]
        fn links_are_refused_and_never_followed() {
            let target = folder_with(&["secret/film.mkv"]);
            let secret = target.path().join("secret");

            // To a file, to a folder, inside a folder, and to nothing.
            for (link, target) in [
                ("film.mkv", secret.join("film.mkv")),
                ("folder", secret.clone()),
                ("Matrix/link.mkv", secret.join("film.mkv")),
                ("broken.mkv", secret.join("absent")),
            ] {
                let dir = folder_with(&[]);
                let link = dir.path().join(link);
                fs::create_dir_all(link.parent().unwrap()).unwrap();
                symlink(target, &link).unwrap();
                assert_eq!(single(&dir, Kind::Film), Err(Refusal::Link), "{link:?}");
            }
            assert!(secret.join("film.mkv").exists());
        }

        #[test]
        fn special_files_are_refused() {
            let dir = folder_with(&[]);
            let _socket = UnixListener::bind(dir.path().join("a.mkv")).unwrap();
            assert_eq!(
                single(&dir, Kind::Film),
                Err(Refusal::ForbiddenFile("a.mkv".to_owned()))
            );
        }

        #[test]
        fn invalid_names_are_refused() {
            refused(&["line\nbreak.mkv"], Refusal::InvalidName);
            refused(&["Matrix/tab\t.mkv"], Refusal::InvalidName);

            let dir = folder_with(&[]);
            let name = std::ffi::OsStr::from_bytes(b"not-utf8-\xff.mkv");
            fs::write(dir.path().join(name), "").unwrap();
            assert_eq!(single(&dir, Kind::Film), Err(Refusal::InvalidName));
        }
    }
}
