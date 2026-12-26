use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{Candidate, Error, Kind, ParsedName};

/// What is remembered from one run to the next.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)] // absent fields get their default value: a later version can add some
pub struct State {
    /// Number of the next question.
    pub next_question: u32,
    /// Position in the answers of Telegram.
    pub offset: i64,
    /// When the last answer was received, in seconds since 1970.
    pub offset_date: u64,
    /// Items waiting for an answer, by question number.
    pub pending: BTreeMap<u32, Pending>,
    /// Series already chosen by the user, by simplified title: asked once per series.
    pub known_series: BTreeMap<String, Candidate>,
    /// Everything filed so far, with its date.
    pub imported: Vec<Imported>,
}

/// An item waiting for an answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    /// Where the item waits.
    pub path: PathBuf,
    /// Film or series.
    pub kind: Kind,
    /// What was read in its name.
    pub name: ParsedName,
    /// Titles that may be the right one.
    pub candidates: Vec<Candidate>,
    /// The question on Telegram, once sent.
    pub message_id: Option<i64>,
    /// The message with a text field, when the user chose to write the title.
    pub prompt_id: Option<i64>,
}

/// A video added to the library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Imported {
    /// The video, in the library.
    pub path: PathBuf,
    /// Film or series.
    pub kind: Kind,
    /// Number of the title on TMDB.
    pub tmdb_id: u64,
    /// When it was filed, in seconds since 1970.
    pub date: u64,
}

impl State {
    /// Reads the state. A missing file is a first run: returns the default state.
    // Any other problem is an error: an empty state would forget the waiting items.
    pub fn load(path: &Path) -> Result<Self, Error> {
        let json = match fs::read_to_string(path) {
            Ok(json) => json,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(source) => {
                return Err(Error::ReadState {
                    path: path.to_owned(),
                    source,
                });
            }
        };
        serde_json::from_str(&json).map_err(|source| Error::ParseState {
            path: path.to_owned(),
            source,
        })
    }

    /// Writes the state as indented JSON, creating the parent directory if needed.
    pub fn save(&self, path: &Path) -> Result<(), Error> {
        self.write(path).map_err(|source| Error::WriteState {
            path: path.to_owned(),
            source,
        })
    }

    fn write(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)?;

        // Write next to the real file, then rename: after a power cut,
        // the file is either the old one or the new one, never half of it.
        let mut temporary = path.as_os_str().to_owned();
        temporary.push(".tmp");
        let mut file = File::create(&temporary)?;
        file.write_all(json.as_bytes())?;
        file.sync_all()?; // the data must be on the disk before the rename
        drop(file); // close it first: Windows may refuse to rename an open file
        fs::rename(&temporary, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse_film;

    fn sample() -> State {
        let matrix = Candidate {
            id: 603,
            title: "Matrix".to_owned(),
            original_title: "The Matrix".to_owned(),
            year: Some(1999),
        };
        let pending = Pending {
            path: "/srv/media/import/pending/matrix.mkv".into(),
            kind: Kind::Film,
            name: parse_film("matrix"),
            candidates: vec![matrix.clone()],
            message_id: Some(7),
            prompt_id: Some(8),
        };
        State {
            next_question: 4,
            offset: 12,
            offset_date: 1_700_000_000,
            pending: BTreeMap::from([(3, pending)]),
            known_series: BTreeMap::from([("dark".to_owned(), matrix)]),
            imported: vec![Imported {
                path: "/srv/media/library/films/a.mkv".into(),
                kind: Kind::Film,
                tmdb_id: 603,
                date: 1_700_000_000,
            }],
        }
    }

    #[test]
    fn missing_file_is_a_first_run() {
        let dir = tempfile::tempdir().unwrap();
        let state = State::load(&dir.path().join("state.json")).unwrap();
        assert_eq!(state, State::default());
    }

    #[test]
    fn saved_state_is_loaded_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a/b/state.json"); // the folders are created
        sample().save(&path).unwrap();
        assert_eq!(State::load(&path).unwrap(), sample());
    }

    #[test]
    fn second_save_replaces_the_file_and_leaves_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        sample().save(&path).unwrap();
        State::default().save(&path).unwrap();
        assert_eq!(State::load(&path).unwrap(), State::default());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn invalid_file_is_an_error_and_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        fs::write(&path, "not json").unwrap();
        assert!(matches!(State::load(&path), Err(Error::ParseState { .. })));
        assert_eq!(fs::read_to_string(&path).unwrap(), "not json");
    }

    #[test]
    fn unreadable_or_unwritable_path_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        // A folder is not a file.
        assert!(matches!(
            State::load(dir.path()),
            Err(Error::ReadState { .. })
        ));
        let blocker = dir.path().join("file");
        fs::write(&blocker, "").unwrap();
        assert!(matches!(
            sample().save(&blocker.join("state.json")),
            Err(Error::WriteState { .. })
        ));
    }
}
