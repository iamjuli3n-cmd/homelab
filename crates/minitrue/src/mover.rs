use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::{fs, io};

use crate::Error;

/// Moves one file, creating the folders it needs. Never replaces an existing file.
/// Both paths must be on the same file system.
pub fn move_file(from: &Path, to: &Path) -> Result<(), Error> {
    let failed = |source| failed(from, source);
    if let Some(folder) = to.parent() {
        fs::create_dir_all(folder).map_err(failed)?;
    }
    // Not fs::rename: on Linux it silently replaces the destination.
    // hard_link gives the file a second name, and fails if that name is taken.
    match fs::hard_link(from, to) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
            // A previous move may have stopped just before removing the first name.
            if !is_second_name(from, to).map_err(failed)? {
                return Err(Error::AlreadyExists(to.to_owned()));
            }
        }
        Err(err) => return Err(failed(err)),
    }
    // Removes the first name only: the content stays under the second one.
    fs::remove_file(from).map_err(failed)
}

/// Moves an item, file or folder, into `folder`. Adds ` (2)`, ` (3)`... when its name is taken.
/// Returns its new path.
pub fn set_aside(item: &Path, folder: &Path) -> Result<PathBuf, Error> {
    let to = free_path(item, folder)?;
    place(item, &to)?;
    Ok(to)
}

/// Path that `set_aside` gives to the item.
pub(crate) fn free_path(item: &Path, folder: &Path) -> Result<PathBuf, Error> {
    let is_folder = fs::symlink_metadata(item)
        .map_err(|source| failed(item, source))?
        .is_dir();
    let mut number = 1;
    loop {
        let to = folder.join(numbered_name(item, is_folder, number));
        if is_free(item, &to).map_err(|source| failed(item, source))? {
            return Ok(to);
        }
        number += 1;
    }
}

/// Moves an item, file or folder, to a free path.
pub(crate) fn place(item: &Path, to: &Path) -> Result<(), Error> {
    let failed = |source| failed(item, source);
    let file_type = fs::symlink_metadata(item).map_err(failed)?.file_type();
    if file_type.is_file() {
        return move_file(item, to);
    }
    // Folders and links cannot have two names, so they are renamed.
    if fs::symlink_metadata(to).is_ok() {
        return Err(Error::AlreadyExists(to.to_owned()));
    }
    if let Some(folder) = to.parent() {
        fs::create_dir_all(folder).map_err(failed)?;
    }
    fs::rename(item, to).map_err(failed)
}

/// True when `item` can be moved to `to`: nothing there, or a move that was interrupted.
pub(crate) fn is_free(item: &Path, to: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(to) {
        Ok(_) => is_second_name(item, to),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(err) => Err(err),
    }
}

fn failed(path: &Path, source: io::Error) -> Error {
    Error::Move {
        path: path.to_owned(),
        source,
    }
}

/// `film.mkv`, then `film (2).mkv`. The dots of a folder name are not an extension.
fn numbered_name(item: &Path, is_folder: bool, number: u32) -> OsString {
    // OsString: refused items may have names that are not valid text.
    let full = item.file_name().unwrap_or_default();
    if number == 1 {
        return full.to_owned();
    }
    let (stem, extension) = if is_folder {
        (full, None)
    } else {
        (item.file_stem().unwrap_or(full), item.extension())
    };
    let mut name = stem.to_owned();
    name.push(format!(" ({number})"));
    if let Some(extension) = extension {
        name.push(".");
        name.push(extension);
    }
    name
}

/// True when both paths are two names of the same file: same disk, same number (inode).
#[cfg(unix)]
fn is_second_name(from: &Path, to: &Path) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;

    let (a, b) = (fs::symlink_metadata(from)?, fs::symlink_metadata(to)?);
    let same_file = a.dev() == b.dev() && a.ino() == b.ino();
    // The very same path is not a second name: removing it would lose the file.
    Ok(same_file && fs::canonicalize(from)? != fs::canonicalize(to)?)
}

/// The tool runs on Linux. Elsewhere, an existing file is always considered to be another one.
#[cfg(not(unix))]
fn is_second_name(_from: &Path, _to: &Path) -> io::Result<bool> {
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    #[test]
    fn moves_to_a_new_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("a.mkv"), dir.path().join("x/y/b.mkv"));
        fs::write(&from, "film").unwrap();
        move_file(&from, &to).unwrap();
        assert!(!from.exists());
        assert_eq!(read(&to), "film");
    }

    #[test]
    fn never_replaces_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("a.mkv"), dir.path().join("b.mkv"));
        fs::write(&from, "new").unwrap();
        fs::write(&to, "old").unwrap();
        let err = move_file(&from, &to).unwrap_err();
        assert!(matches!(err, Error::AlreadyExists(path) if path == to));
        assert_eq!((read(&from), read(&to)), ("new".into(), "old".into()));
    }

    #[test]
    fn moving_a_file_onto_itself_keeps_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mkv");
        fs::write(&path, "film").unwrap();
        assert!(matches!(
            move_file(&path, &path),
            Err(Error::AlreadyExists(_))
        ));
        assert_eq!(read(&path), "film");
    }

    #[test]
    fn missing_source_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let absent = dir.path().join("absent.mkv");
        for result in [
            move_file(&absent, &dir.path().join("b.mkv")),
            set_aside(&absent, dir.path()).map(|_| ()),
        ] {
            assert!(matches!(result, Err(Error::Move { path, .. }) if path == absent));
        }
    }

    #[test]
    fn explanation_of_the_system_is_kept() {
        // Folders cannot be moved this way: the real reason must be reported.
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder");
        fs::create_dir(&folder).unwrap();
        let Err(Error::Move { source, .. }) = move_file(&folder, &dir.path().join("b")) else {
            panic!("a folder must be refused");
        };
        assert_eq!(source.kind(), io::ErrorKind::PermissionDenied);
        assert!(folder.exists());
    }

    #[test]
    fn files_set_aside_never_replace_each_other() {
        let dir = tempfile::tempdir().unwrap();
        let (item, rejected) = (dir.path().join("a.b.mkv"), dir.path().join("rejected"));
        for (content, expected) in [("1", "a.b.mkv"), ("2", "a.b (2).mkv"), ("3", "a.b (3).mkv")] {
            fs::write(&item, content).unwrap();
            assert_eq!(
                set_aside(&item, &rejected).unwrap(),
                rejected.join(expected)
            );
            assert!(!item.exists());
        }
        assert_eq!(read(&rejected.join("a.b.mkv")), "1");
        assert_eq!(read(&rejected.join("a.b (2).mkv")), "2");
        assert_eq!(read(&rejected.join("a.b (3).mkv")), "3");
    }

    #[test]
    fn folders_set_aside_never_replace_each_other() {
        let dir = tempfile::tempdir().unwrap();
        let (item, rejected) = (dir.path().join("Matrix.1999"), dir.path().join("rejected"));
        for (content, expected) in [("1", "Matrix.1999"), ("2", "Matrix.1999 (2)")] {
            fs::create_dir(&item).unwrap();
            fs::write(item.join("film.mkv"), content).unwrap();
            let moved = set_aside(&item, &rejected).unwrap();
            assert_eq!(moved, rejected.join(expected));
            assert!(!item.exists());
        }
        assert_eq!(read(&rejected.join("Matrix.1999/film.mkv")), "1");
        assert_eq!(read(&rejected.join("Matrix.1999 (2)/film.mkv")), "2");
    }

    #[cfg(unix)]
    mod unix {
        use super::*;
        use std::os::unix::fs::symlink;

        #[test]
        fn interrupted_move_is_finished() {
            let dir = tempfile::tempdir().unwrap();
            let (from, to) = (dir.path().join("a.mkv"), dir.path().join("b.mkv"));
            fs::write(&from, "film").unwrap();
            fs::hard_link(&from, &to).unwrap(); // where the first run stopped
            move_file(&from, &to).unwrap();
            assert!(!from.exists());
            assert_eq!(read(&to), "film");
        }

        #[test]
        fn place_that_cannot_be_checked_is_not_free() {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("a.mkv");
            fs::write(&file, "film").unwrap();
            // A file is not a folder: the system cannot tell what is inside.
            assert!(is_free(&file, &file.join("b.mkv")).is_err());
        }

        #[test]
        fn same_file_through_a_linked_folder_is_kept() {
            let dir = tempfile::tempdir().unwrap();
            let real = dir.path().join("real");
            fs::create_dir(&real).unwrap();
            fs::write(real.join("a.mkv"), "film").unwrap();
            symlink(&real, dir.path().join("link")).unwrap();
            let result = move_file(&real.join("a.mkv"), &dir.path().join("link/a.mkv"));
            assert!(matches!(result, Err(Error::AlreadyExists(_))));
            assert_eq!(read(&real.join("a.mkv")), "film");
        }

        #[test]
        fn link_is_set_aside_without_touching_its_target() {
            let dir = tempfile::tempdir().unwrap();
            let (target, link) = (dir.path().join("target"), dir.path().join("a.mkv"));
            fs::write(&target, "secret").unwrap();
            let rejected = dir.path().join("rejected");
            for expected in ["a.mkv", "a (2).mkv"] {
                symlink(&target, &link).unwrap();
                let moved = set_aside(&link, &rejected).unwrap();
                assert_eq!(moved, rejected.join(expected));
                assert_eq!(fs::read_link(&moved).unwrap(), target);
            }
            assert_eq!(read(&target), "secret");
        }
    }
}
