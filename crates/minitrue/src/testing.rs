//! Fake outside world, shared by the tests of this crate.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use notif::{Answer, Choice, Notification, Priority};
use tempfile::TempDir;

use crate::{Candidate, Catalogue, Error, Importer, Kind, Messenger, Problems, State, normalise};

pub const NOW: u64 = 1_700_000_000;
pub const MATRIX: &str = "library/films/Matrix (1999) [tmdbid-603]/Matrix (1999) [tmdbid-603]";
pub const DARK: &str = "library/series/Dark (2017) [tmdbid-70523]/Season 01/Dark";

pub fn candidate(id: u64, title: &str, year: u16) -> Candidate {
    Candidate {
        id,
        title: title.to_owned(),
        original_title: title.to_owned(),
        year: Some(year),
    }
}

/// Finds the titles that start with the searched text; fails for "panne".
pub struct FakeCatalogue {
    pub searches: RefCell<Vec<String>>,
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

/// What the user does in the chat, one entry per call. `None`: the network is down.
pub type Script = VecDeque<Option<Vec<Answer>>>;

#[derive(Default)]
pub struct FakeMessenger {
    pub sent: RefCell<Vec<Notification>>,
    pub broken: Cell<bool>,
    /// Questions with buttons. The id of a message is its position in all of them, from 100.
    pub asked: RefCell<Vec<(i64, Notification, Vec<Choice>)>>,
    /// Questions with a text field.
    pub prompts: RefCell<Vec<(i64, Notification)>>,
    pub closed: RefCell<Vec<(i64, String)>>,
    /// Answers given by a call that waits.
    pub script: RefCell<Script>,
    /// Answers given by a call that does not wait: they arrived earlier.
    pub old: RefCell<Vec<Answer>>,
    pub offsets: RefCell<Vec<i64>>,
}

impl FakeMessenger {
    fn check(&self) -> Result<(), notif::Error> {
        match self.broken.get() {
            true => Err(notif::Error::MissingSetting("TEST")),
            false => Ok(()),
        }
    }

    fn next_id(&self) -> i64 {
        100 + (self.asked.borrow().len() + self.prompts.borrow().len()) as i64
    }
}

impl Messenger for FakeMessenger {
    fn send(&self, notification: &Notification) -> Result<(), notif::Error> {
        self.check()?;
        self.sent.borrow_mut().push(notification.clone());
        Ok(())
    }

    fn ask(&self, notification: &Notification, choices: &[Choice]) -> Result<i64, notif::Error> {
        self.check()?;
        let id = self.next_id();
        let question = (id, notification.clone(), choices.to_vec());
        self.asked.borrow_mut().push(question);
        Ok(id)
    }

    fn ask_text(&self, notification: &Notification, _example: &str) -> Result<i64, notif::Error> {
        self.check()?;
        let id = self.next_id();
        self.prompts.borrow_mut().push((id, notification.clone()));
        Ok(id)
    }

    fn answers(&self, offset: i64, wait: Duration) -> Result<(i64, Vec<Answer>), notif::Error> {
        self.check()?;
        self.offsets.borrow_mut().push(offset);
        let answers = if wait.is_zero() {
            self.old.take()
        } else {
            let next = self.script.borrow_mut().pop_front();
            next.expect("the program waits for an answer that never comes")
                .ok_or(notif::Error::InvalidAnswer)?
        };
        Ok((offset + answers.len() as i64, answers))
    }

    fn close(&self, message_id: i64, text: &str) -> Result<(), notif::Error> {
        self.check()?;
        self.closed.borrow_mut().push((message_id, text.to_owned()));
        Ok(())
    }
}

/// A temporary media folder, with everything needed to run an import.
pub struct Media {
    pub dir: TempDir,
    pub catalogue: FakeCatalogue,
    pub messenger: FakeMessenger,
}

impl Media {
    /// The content of each file is its own name, to recognise it after a move.
    pub fn new(ready: &[&str]) -> Self {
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

    pub fn path(&self, relative: &str) -> PathBuf {
        self.dir.path().join(relative)
    }

    pub fn write(&self, relative: &str) {
        let path = self.path(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, path.file_name().unwrap().to_str().unwrap()).unwrap();
    }

    pub fn import<T>(&self, work: impl FnOnce(&Importer) -> Result<T, Error>) -> Result<T, Error> {
        work(&Importer {
            media: self.dir.path(),
            state: &self.path("state.json"),
            catalogue: &self.catalogue,
        })
    }

    pub fn run(&self) -> Problems {
        self.import(|importer| importer.run(&self.messenger, NOW))
            .unwrap()
    }

    pub fn preview(&self) -> (Vec<String>, Problems) {
        self.import(|importer| importer.preview()).unwrap()
    }

    /// Runs without any problem.
    #[track_caller]
    pub fn run_ok(&self) {
        let problems = self.run();
        assert!(problems.failures.is_empty(), "{problems:?}");
        assert!(problems.unsent.is_empty(), "{problems:?}");
    }

    pub fn state(&self) -> State {
        State::load(&self.path("state.json")).unwrap()
    }

    /// Every file of the media folder, except the state, sorted.
    pub fn files(&self) -> Vec<String> {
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

    pub fn read(&self, relative: &str) -> String {
        fs::read_to_string(self.path(relative)).unwrap()
    }

    pub fn messages(&self) -> Vec<(Priority, String, String)> {
        let sent = self.messenger.sent.borrow();
        sent.iter()
            .map(|n| (n.priority, n.title.clone(), n.message.clone()))
            .collect()
    }
}

pub fn message(priority: Priority, title: &str, text: &str) -> (Priority, String, String) {
    (priority, title.to_owned(), text.to_owned())
}
