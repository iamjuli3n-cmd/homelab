use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{Counters, Error};

/// What is remembered from one run to the next.
// BTreeMap/BTreeSet rather than HashMap/HashSet: keys stay sorted, so the order is predictable.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)] // absent fields get their default value: a later version can add some
pub struct State {
    /// Known disks, by serial number: device names such as /dev/sdb can change after a reboot.
    pub disks: BTreeMap<String, DiskState>,
    /// Devices that could not be read, already reported.
    pub unreadable: BTreeSet<String>,
}

/// Last known situation of a disk. The flags are true once the problem has been reported.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DiskState {
    /// Commercial model name.
    pub model: String,
    /// Last known error counters.
    pub counters: Counters,
    /// The disk reports that it is failing.
    pub failing: bool,
    /// The disk is too hot.
    pub hot: bool,
    /// The disk is no longer detected.
    pub missing: bool,
}

impl State {
    /// Reads the state. A missing file is a first run: returns the default state.
    // Any other problem is an error: starting again from an empty state would hide an increase.
    pub fn load(path: &Path) -> Result<Self, Error> {
        let json = match fs::read_to_string(path) {
            Ok(json) => json,
            // A match guard (`if`) refines the pattern: only "not found" is accepted.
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

    /// Same as `save`, with plain I/O errors: `?` stays usable on every line.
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

    fn sample() -> State {
        let disk = DiskState {
            model: "ST1000".to_owned(),
            counters: Counters {
                reallocated: Some(8),
                pending: None,
                uncorrectable: Some(0),
                crc_errors: Some(12),
            },
            failing: true,
            hot: false,
            missing: true,
        };
        State {
            disks: BTreeMap::from([("S1".to_owned(), disk)]),
            unreadable: BTreeSet::from(["/dev/sdb".to_owned()]),
        }
    }

    // tempdir() creates a unique directory, deleted when `dir` goes out of scope.

    #[test]
    fn missing_file_is_a_first_run() {
        let dir = tempfile::tempdir().unwrap();
        let state = State::load(&dir.path().join("state.json")).unwrap();
        assert_eq!(state, State::default());
    }

    #[test]
    fn saved_state_is_loaded_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        sample().save(&path).unwrap();
        assert_eq!(State::load(&path).unwrap(), sample());
    }

    #[test]
    fn missing_directory_is_created() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a/b/state.json");
        sample().save(&path).unwrap();
        assert!(path.is_file());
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
    fn absent_fields_get_their_default() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        fs::write(&path, "{}").unwrap();
        assert_eq!(State::load(&path).unwrap(), State::default());
    }

    #[test]
    fn unreadable_path_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        // A directory exists but cannot be read as a file.
        assert!(matches!(
            State::load(dir.path()),
            Err(Error::ReadState { .. })
        ));
    }

    #[test]
    fn failed_save_names_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let blocker = dir.path().join("file");
        fs::write(&blocker, "").unwrap();
        // The parent is a file, so the directory cannot be created.
        let err = sample().save(&blocker.join("state.json")).unwrap_err();
        assert!(matches!(err, Error::WriteState { .. }));
        assert!(err.to_string().contains("state.json"));
    }
}
