//! Questions about the doubtful titles, and what to do with their answers.

use std::collections::BTreeSet;
use std::time::Duration;

use notif::{Answer, Choice, Notification, Priority};

use crate::import::{series_key, shown_name, with_year};
use crate::inbox::inspect_path;
use crate::{
    Candidate, Decision, Error, Importer, Kind, Messenger, Pending, Problems, State, decide,
    normalise, parse_film,
};

/// How long Telegram holds a request when nothing happens. The arrival folder is checked in between.
const WAIT: Duration = Duration::from_secs(50);
/// Pause after a network error.
const RETRY_AFTER: Duration = Duration::from_secs(60);
/// Telegram keeps answers for one day, and may restart its numbering after a quiet week.
/// In between, an old position is useless, then harmful: it is forgotten.
const POSITION_LIFETIME: u64 = 2 * 24 * 3600;

/// Data of the button that opens a text field.
const WRITE: &str = "write";
const EXAMPLE: &str = "Matrix 1999";

/// What is needed to react to an answer.
struct Chat<'a> {
    messenger: &'a dyn Messenger,
    now: u64,
    problems: &'a mut Problems,
}

impl Importer<'_> {
    /// Imports, then waits for the answers as long as a question is open. Files that arrive in
    /// the meantime are handled too. Returns false if some items could not be handled.
    ///
    /// `clock` gives the seconds since 1970, `pause` sleeps, `report` receives the problems of
    /// each step.
    pub fn serve(
        &self,
        messenger: &dyn Messenger,
        clock: &dyn Fn() -> u64,
        pause: &dyn Fn(Duration),
        report: &mut dyn FnMut(&Problems),
    ) -> Result<bool, Error> {
        loop {
            let problems = self.run(messenger, clock())?;
            report(&problems);
            if State::load(self.state)?.pending.is_empty() {
                return Ok(problems.failures.is_empty());
            }

            let problems = self.read_answers(messenger, clock(), WAIT)?;
            report(&problems);
            if problems.unread.is_some() {
                pause(RETRY_AFTER);
            }
        }
    }

    /// Waits up to `wait` for answers, and applies them.
    pub fn read_answers(
        &self,
        messenger: &dyn Messenger,
        now: u64,
        wait: Duration,
    ) -> Result<Problems, Error> {
        let mut state = State::load(self.state)?;
        let mut problems = Problems::default();
        if state.pending.is_empty() {
            return Ok(problems);
        }
        let answers = match self.receive(&mut state, messenger, now, wait)? {
            Ok(answers) => answers,
            Err(err) => {
                problems.unread = Some(err);
                return Ok(problems);
            }
        };
        let mut chat = Chat {
            messenger,
            now,
            problems: &mut problems,
        };
        for answer in answers {
            match answer {
                Answer::Choice { message_id, data } => {
                    self.pressed(message_id, &data, &mut state, &mut chat)?;
                }
                Answer::Text { in_reply_to, text } => {
                    self.written(in_reply_to, &text, &mut state, &mut chat)?;
                }
            }
        }
        // A written title may lead to another question.
        self.ask_questions(&mut state, messenger, now, &mut problems)?;
        Ok(problems)
    }

    /// Reads the answers and saves the new position at once, before they are applied: after a
    /// power cut, an answer may be lost, and the question is still open. The other way round, a
    /// title written for one file could be applied again, to another one.
    fn receive(
        &self,
        state: &mut State,
        messenger: &dyn Messenger,
        now: u64,
        wait: Duration,
    ) -> Result<Result<Vec<Answer>, notif::Error>, Error> {
        let is_recent = now.saturating_sub(state.offset_date) < POSITION_LIFETIME;
        let offset = if is_recent { state.offset } else { 0 };
        match messenger.answers(offset, wait) {
            Ok((next, answers)) => {
                if next != offset {
                    state.offset = next;
                    state.offset_date = now;
                    state.save(self.state)?;
                }
                Ok(Ok(answers))
            }
            Err(err) => Ok(Err(err)),
        }
    }

    /// Sends the questions that were not sent yet. One question per series.
    pub(crate) fn ask_questions(
        &self,
        state: &mut State,
        messenger: &dyn Messenger,
        now: u64,
        problems: &mut Problems,
    ) -> Result<(), Error> {
        if state.pending.values().all(|p| p.message_id.is_some()) {
            return Ok(());
        }
        // Nothing was asked: what the user wrote so far is not an answer.
        if state.pending.values().all(|p| p.message_id.is_none())
            && let Err(err) = self.receive(state, messenger, now, Duration::ZERO)?
        {
            problems.unsent.push(err); // asked again at the next run
            return Ok(());
        }

        let mut asked: BTreeSet<String> = state
            .pending
            .values()
            .filter(|pending| pending.message_id.is_some())
            .filter_map(shared_key)
            .collect();
        let waiting: Vec<u32> = state.pending.keys().copied().collect();
        for question in waiting {
            let Some(pending) = state.pending.get_mut(&question) else {
                continue;
            };
            if pending.message_id.is_some() {
                continue;
            }
            // insert() returns false when the key was already there.
            if shared_key(pending).is_some_and(|key| !asked.insert(key)) {
                continue;
            }
            let sent = messenger.ask(&question_text(pending), &buttons(question, pending));
            if let Some(id) = problems.note(sent) {
                pending.message_id = Some(id);
                state.save(self.state)?;
            }
        }
        Ok(())
    }

    /// A button was pressed. Its data comes from outside: everything is checked.
    fn pressed(
        &self,
        message_id: i64,
        data: &str,
        state: &mut State,
        chat: &mut Chat,
    ) -> Result<(), Error> {
        let Some((question, choice)) = data.split_once(':') else {
            return Ok(());
        };
        let Some((question, pending)) = question
            .parse()
            .ok()
            .and_then(|question: u32| Some((question, state.pending.get_mut(&question)?)))
        else {
            return Ok(()); // already answered
        };
        // An older question about the same file had other candidates.
        if pending.message_id != Some(message_id) {
            return Ok(());
        }

        if choice != WRITE {
            let index = choice.parse().ok();
            let title = index.and_then(|index: usize| pending.candidates.get(index).cloned());
            return match title {
                Some(title) => self.choose(question, title, state, chat),
                None => Ok(()),
            };
        }
        if pending.prompt_id.is_some() {
            return Ok(()); // pressed twice
        }
        let name = shown_name(&pending.path);
        let prompt = Notification::new("Écris le titre", format!("{name}\nAjoute l'année."));
        if let Some(id) = chat
            .problems
            .note(chat.messenger.ask_text(&prompt, EXAMPLE))
        {
            pending.prompt_id = Some(id);
            state.save(self.state)?;
            let text = format!("✏️ {name} : j'attends ton titre");
            chat.problems.note(chat.messenger.close(message_id, &text));
        }
        Ok(())
    }

    /// A text was written: finds the question, and searches this title.
    fn written(
        &self,
        in_reply_to: Option<i64>,
        text: &str,
        state: &mut State,
        chat: &mut Chat,
    ) -> Result<(), Error> {
        let Some(question) = target(in_reply_to, state) else {
            // Without any open question, the text is not for this program.
            if state.pending.values().any(|p| p.message_id.is_some()) {
                let hint = "Choisis d'abord « ✏️ Écrire le titre » sous la bonne question.";
                let hint = Notification::new("Quel fichier ?", hint);
                chat.problems.note(chat.messenger.send(&hint));
            }
            return Ok(());
        };
        let Some(pending) = state.pending.get_mut(&question) else {
            return Ok(());
        };

        let text = text.trim();
        let name = parse_film(text);
        let results = if normalise(&name.title).is_empty() {
            Vec::new()
        } else {
            match self.catalogue.search(pending.kind, &name.title, name.year) {
                Ok(results) => results,
                Err(err) => {
                    chat.problems.failures.push((pending.path.clone(), err));
                    let text = format!("Renvoie « {text} » dans quelques minutes.");
                    let sorry = Notification::new("TMDB ne répond pas", text);
                    chat.problems.note(chat.messenger.send(&sorry));
                    return Ok(());
                }
            }
        };

        match decide(&name, &results) {
            Decision::Certain(title) => self.choose(question, title, state, chat),
            Decision::Ask(candidates) if candidates.is_empty() => {
                let text = format!("« {text} » : essaie un autre titre, ou le titre original.");
                let prompt = Notification::new("Aucun résultat", text);
                if let Some(id) = chat
                    .problems
                    .note(chat.messenger.ask_text(&prompt, EXAMPLE))
                {
                    pending.prompt_id = Some(id);
                    state.save(self.state)?;
                }
                Ok(())
            }
            Decision::Ask(candidates) => {
                // A new question, with the new titles. `name` stays the one of the file.
                let old = pending.message_id.take();
                pending.prompt_id = None;
                pending.candidates = candidates;
                state.save(self.state)?;
                if let Some(old) = old {
                    let text = format!("🔎 « {text} » : plusieurs titres possibles");
                    chat.problems.note(chat.messenger.close(old, &text));
                }
                Ok(())
            }
        }
    }

    /// Files an item under this title. For a series, also every other item that waits for it.
    fn choose(
        &self,
        question: u32,
        title: Candidate,
        state: &mut State,
        chat: &mut Chat,
    ) -> Result<(), Error> {
        let mut questions = vec![question];
        if let Some(key) = state.pending.get(&question).and_then(shared_key) {
            questions = state
                .pending
                .iter()
                .filter(|(_, pending)| shared_key(pending).as_ref() == Some(&key))
                .map(|(question, _)| *question)
                .collect();
            state.known_series.insert(key, title.clone());
        }
        for question in questions {
            self.file_pending(question, &title, state, chat)?;
        }
        Ok(())
    }

    fn file_pending(
        &self,
        question: u32,
        title: &Candidate,
        state: &mut State,
        chat: &mut Chat,
    ) -> Result<(), Error> {
        let Some(pending) = state.pending.remove(&question) else {
            return Ok(());
        };
        let path = &pending.path;
        let failures = chat.problems.failures.len();

        // Inspected again: the item may have waited for days.
        let plan = match inspect_path(path, pending.kind) {
            Ok(Ok(item)) => self.filing(&item, title.clone()),
            Ok(Err(refusal)) => Ok(Err(refusal)),
            Err(source) => Err(Error::Move {
                path: path.clone(),
                source,
            }),
        };
        let mut closing = format!("✅ C'est noté : {}", with_year(title));
        let mut messages = match plan {
            Ok(Ok(filing)) => self.file(path, filing, state, chat.now, chat.problems)?,
            Ok(Err(refusal)) => {
                closing = format!("❌ {} : {}", with_year(title), refusal.reason());
                self.refuse(path, &refusal, chat.problems)
            }
            Err(err) => {
                chat.problems.failures.push((path.clone(), err));
                Vec::new()
            }
        };

        if chat.problems.failures.len() > failures {
            let text = format!(
                "{} : la question reste ouverte, détail dans le journal du serveur.",
                shown_name(path)
            );
            messages.push(
                Notification::new("Rangement impossible", text).with_priority(Priority::Warning),
            );
            state.pending.insert(question, pending);
        } else if let Some(message) = pending.message_id {
            chat.problems.note(chat.messenger.close(message, &closing));
        }
        state.save(self.state)?;
        for message in messages {
            chat.problems.note(chat.messenger.send(&message));
        }
        Ok(())
    }
}

/// The question a text answers. `None` when it could be about several files.
fn target(in_reply_to: Option<i64>, state: &State) -> Option<u32> {
    // The only question that matches, or None.
    let only = |matches: &dyn Fn(&Pending) -> bool| {
        let mut found = state.pending.iter().filter(|(_, pending)| matches(pending));
        match (found.next(), found.next()) {
            (Some((question, _)), None) => Some(*question),
            _ => None,
        }
    };
    if in_reply_to.is_some() {
        return only(&|p| p.message_id == in_reply_to || p.prompt_id == in_reply_to);
    }
    only(&|p| p.prompt_id.is_some()).or_else(|| only(&|p| p.message_id.is_some()))
}

/// Items with the same key belong to the same series: one answer is enough.
/// `None` for a film, and for an unknown series: two unnamed files may have nothing in common.
fn shared_key(pending: &Pending) -> Option<String> {
    let is_named_series =
        pending.kind == Kind::Series && !normalise(&pending.name.title).is_empty();
    is_named_series.then(|| series_key(&pending.name))
}

fn question_text(pending: &Pending) -> Notification {
    let title = match pending.kind {
        Kind::Film => "Quel est ce film ?",
        Kind::Series => "Quelle est cette série ?",
    };
    let mut text = shown_name(&pending.path);
    if pending.candidates.is_empty() {
        text.push_str("\nAucun résultat sur TMDB.");
    }
    Notification::new(title, text).with_priority(Priority::Warning)
}

fn buttons(question: u32, pending: &Pending) -> Vec<Choice> {
    let titles: Vec<String> = pending.candidates.iter().map(with_year).collect();
    let mut buttons: Vec<Choice> = pending
        .candidates
        .iter()
        .zip(&titles)
        .enumerate()
        .map(|(index, (candidate, title))| {
            // Two films can share their title and year: only their number tells them apart.
            let is_unique = titles.iter().filter(|other| *other == title).count() == 1;
            let label = match is_unique {
                true => title.clone(),
                false => format!("{title}, n° {} sur TMDB", candidate.id),
            };
            Choice {
                label,
                data: format!("{question}:{index}"),
            }
        })
        .collect();
    buttons.push(Choice {
        label: "✏️ Écrire le titre".to_owned(),
        data: format!("{question}:{WRITE}"),
    });
    buttons
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::fs;

    use super::*;
    use crate::testing::*;

    const RELOADED: &str =
        "library/films/Matrix Reloaded (2003) [tmdbid-604]/Matrix Reloaded (2003) [tmdbid-604].mkv";

    fn press(message_id: i64, data: &str) -> Answer {
        Answer::Choice {
            message_id,
            data: data.to_owned(),
        }
    }

    fn text(text: &str) -> Answer {
        reply(None, text)
    }

    fn reply(in_reply_to: Option<i64>, text: &str) -> Answer {
        Answer::Text {
            in_reply_to,
            text: text.to_owned(),
        }
    }

    impl Media {
        /// Applies these answers, given all at once.
        fn answer(&self, answers: Vec<Answer>) -> Problems {
            self.messenger.script.borrow_mut().push_back(Some(answers));
            self.import(|importer| importer.read_answers(&self.messenger, NOW, WAIT))
                .unwrap()
        }

        #[track_caller]
        fn answer_ok(&self, answers: Vec<Answer>) {
            let problems = self.answer(answers);
            assert!(problems.failures.is_empty(), "{problems:?}");
            assert!(problems.unsent.is_empty(), "{problems:?}");
            assert!(problems.unread.is_none(), "{problems:?}");
        }

        /// Runs the whole program with this script. Returns its result and its pauses.
        fn serve(&self, script: Vec<Option<Vec<Answer>>>) -> (bool, Vec<Duration>) {
            self.messenger.script.replace(script.into());
            let pauses = RefCell::new(Vec::new());
            let result = self.import(|importer| {
                importer.serve(
                    &self.messenger,
                    &|| NOW,
                    &|pause| pauses.borrow_mut().push(pause),
                    &mut |_| {},
                )
            });
            assert!(self.messenger.script.borrow().is_empty());
            (result.unwrap(), pauses.into_inner())
        }

        /// Message ids and texts of the closed questions.
        fn closed(&self) -> Vec<(i64, String)> {
            self.messenger.closed.borrow().clone()
        }

        fn labels(&self, question: usize) -> Vec<String> {
            let asked = self.messenger.asked.borrow();
            asked[question].2.iter().map(|c| c.label.clone()).collect()
        }
    }

    #[test]
    fn question_lists_the_candidates() {
        let media = Media::new(&["films/matrix.mkv"]);
        media.run_ok();
        let asked = media.messenger.asked.borrow();
        let (id, question, choices) = &asked[0];
        assert_eq!(*id, 100);
        assert_eq!(question.priority, Priority::Warning);
        assert_eq!(question.title, "Quel est ce film ?");
        assert_eq!(question.message, "matrix.mkv");
        let choices: Vec<_> = choices
            .iter()
            .map(|c| (c.label.as_str(), c.data.as_str()))
            .collect();
        assert_eq!(
            choices,
            [
                ("Matrix (1999)", "0:0"),
                ("Matrix Reloaded (2003)", "0:1"),
                ("✏️ Écrire le titre", "0:write"),
            ]
        );
    }

    #[test]
    fn question_without_candidate_says_so() {
        let media = Media::new(&["series/Unknown.S01E01.mkv"]);
        media.run_ok();
        let asked = media.messenger.asked.borrow();
        assert_eq!(asked[0].1.title, "Quelle est cette série ?");
        assert_eq!(
            asked[0].1.message,
            "Unknown.S01E01.mkv\nAucun résultat sur TMDB."
        );
        assert_eq!(asked[0].2.len(), 1);
    }

    #[test]
    fn identical_titles_can_be_told_apart() {
        let pending = Pending {
            path: "a.mkv".into(),
            kind: Kind::Film,
            name: parse_film("a"),
            candidates: vec![
                candidate(1, "Matrix", 1999),
                candidate(2, "Matrix", 1999),
                candidate(3, "Matrix", 2003),
            ],
            message_id: None,
            prompt_id: None,
        };
        let labels: Vec<_> = buttons(0, &pending).into_iter().map(|c| c.label).collect();
        assert_eq!(
            labels[..3],
            [
                "Matrix (1999), n° 1 sur TMDB",
                "Matrix (1999), n° 2 sur TMDB",
                "Matrix (2003)"
            ]
        );
    }

    #[test]
    fn button_files_the_film_and_ends_the_program() {
        let media = Media::new(&["films/matrix.mkv"]);
        let (success, pauses) = media.serve(vec![Some(vec![press(100, "0:1")])]);
        assert!(success);
        assert!(pauses.is_empty());
        assert_eq!(media.files(), [RELOADED]);
        assert_eq!(
            media.closed(),
            [(100, "✅ C'est noté : Matrix Reloaded (2003)".to_owned())]
        );
        assert_eq!(
            media.messages(),
            [message(
                Priority::Info,
                "Film ajouté",
                "Matrix Reloaded (2003)"
            )]
        );
        let state = media.state();
        assert!(state.pending.is_empty());
        assert_eq!(state.imported[0].tmdb_id, 604);
        assert_eq!(state.imported[0].date, NOW);
        assert!(state.known_series.is_empty()); // only for series
    }

    #[test]
    fn nothing_to_ask_ends_at_once() {
        let media = Media::new(&["films/Matrix.1999.mkv"]);
        assert!(media.serve(vec![]).0);
        assert!(media.messenger.offsets.borrow().is_empty());
        let media = Media::new(&["films/panne.mkv"]);
        assert!(!media.serve(vec![]).0);
    }

    #[test]
    fn title_can_be_written_without_reply() {
        let media = Media::new(&["films/matrix.mkv"]);
        media.serve(vec![
            Some(vec![press(100, "0:write"), press(100, "0:write")]),
            Some(vec![text(" Matrix 1999\n")]),
        ]);
        let prompts = media.messenger.prompts.borrow();
        assert_eq!(prompts.len(), 1); // pressed twice, opened once
        assert_eq!(prompts[0].1.title, "Écris le titre");
        assert_eq!(prompts[0].1.message, "matrix.mkv\nAjoute l'année.");
        assert_eq!(
            media.closed(),
            [
                (100, "✏️ matrix.mkv : j'attends ton titre".to_owned()),
                (100, "✅ C'est noté : Matrix (1999)".to_owned()),
            ]
        );
        assert_eq!(media.files(), [format!("{MATRIX}.mkv")]);
    }

    #[test]
    fn written_title_with_several_results_gives_a_new_question() {
        let media = Media::new(&["films/xyz.mkv"]);
        media.run_ok();
        media.answer_ok(vec![reply(Some(100), "matrix")]);
        assert_eq!(
            media.closed(),
            [(100, "🔎 « matrix » : plusieurs titres possibles".to_owned())]
        );
        assert_eq!(media.labels(1)[0], "Matrix (1999)");
        assert_eq!(media.files(), ["import/pending/xyz.mkv"]);

        // The buttons of the first question no longer count.
        media.answer_ok(vec![press(100, "0:0")]);
        assert_eq!(media.files(), ["import/pending/xyz.mkv"]);
        media.answer_ok(vec![press(101, "0:0")]);
        assert_eq!(media.files(), [format!("{MATRIX}.mkv")]);
    }

    #[test]
    fn unknown_title_opens_the_text_field_again() {
        let media = Media::new(&["films/matrix.mkv"]);
        media.run_ok();
        media.answer_ok(vec![press(100, "0:write"), text("zzz"), text("???")]);
        let titles: Vec<_> = media
            .messenger
            .prompts
            .borrow()
            .iter()
            .map(|(id, prompt)| (*id, prompt.title.clone()))
            .collect();
        assert_eq!(
            titles,
            [
                (101, "Écris le titre".to_owned()),
                (102, "Aucun résultat".to_owned()),
                (103, "Aucun résultat".to_owned()),
            ]
        );
        assert_eq!(*media.catalogue.searches.borrow(), ["matrix", "zzz"]);
        media.answer_ok(vec![reply(Some(103), "Matrix 1999")]);
        assert_eq!(media.files(), [format!("{MATRIX}.mkv")]);
    }

    #[test]
    fn text_about_an_unknown_file_gives_a_hint() {
        let media = Media::new(&["films/matrix.mkv", "films/xyz.mkv"]);
        media.run_ok();
        let hint = message(
            Priority::Info,
            "Quel fichier ?",
            "Choisis d'abord « ✏️ Écrire le titre » sous la bonne question.",
        );
        media.answer_ok(vec![text("Matrix 1999")]);
        assert_eq!(media.messages().len(), 1);
        media.answer_ok(vec![reply(Some(55), "Matrix 1999")]); // an unrelated message
        assert_eq!(media.messages(), [hint.clone(), hint]);
        assert_eq!(media.files().len(), 2);

        // Once a text field is open, a plain text is for this file.
        media.answer_ok(vec![press(101, "1:write"), text("Matrix 1999")]);
        assert_eq!(
            media.files(),
            [
                "import/pending/matrix.mkv".to_owned(),
                format!("{MATRIX}.mkv")
            ]
        );
    }

    #[test]
    fn plain_text_is_enough_for_a_single_question() {
        let media = Media::new(&["films/xyz.mkv"]);
        media.run_ok();
        media.answer_ok(vec![text("Matrix 1999")]);
        assert_eq!(media.files(), [format!("{MATRIX}.mkv")]);
    }

    #[test]
    fn failed_search_keeps_the_question_open() {
        let media = Media::new(&["films/xyz.mkv"]);
        media.run_ok();
        let problems = media.answer(vec![text("panne")]);
        assert_eq!(problems.failures.len(), 1);
        assert_eq!(
            media.messages(),
            [message(
                Priority::Info,
                "TMDB ne répond pas",
                "Renvoie « panne » dans quelques minutes."
            )]
        );
        assert_eq!(media.state().pending[&0].message_id, Some(100));
        assert!(media.closed().is_empty());
    }

    #[test]
    fn same_answer_twice_is_applied_once() {
        let media = Media::new(&["films/matrix.mkv", "films/xyz.mkv"]);
        media.run_ok();
        media.answer_ok(vec![press(100, "0:0"), press(100, "0:0")]);
        media.answer_ok(vec![press(100, "0:0")]);
        assert_eq!(
            media.files(),
            ["import/pending/xyz.mkv".to_owned(), format!("{MATRIX}.mkv")]
        );
        assert_eq!(media.messages().len(), 1);
    }

    #[test]
    fn invalid_data_is_ignored() {
        let media = Media::new(&["films/matrix.mkv"]);
        media.run_ok();
        let state = media.state();
        for data in ["999:0", "0:99", "abc", "0:../../x", "0:", ":0", "-1:0", ""] {
            media.answer_ok(vec![press(100, data)]);
        }
        assert_eq!(media.files(), ["import/pending/matrix.mkv"]);
        assert_eq!(media.state().pending, state.pending);
    }

    #[test]
    fn one_answer_is_enough_for_a_series() {
        let media = Media::new(&[
            "series/Foo.S01E01.mkv",
            "series/Foo.S01E02.mkv",
            "series/foo.s01e03.mkv",
            "series/Bar.S01E01.mkv",
        ]);
        media.run_ok();
        assert_eq!(media.messenger.asked.borrow().len(), 2); // Bar and Foo
        let foo = media
            .state()
            .pending
            .into_iter()
            .find(|(_, p)| p.message_id.is_some() && p.name.title == "Foo");
        let message_id = foo.unwrap().1.message_id;
        media.answer_ok(vec![reply(message_id, "Dark 2017")]);
        assert_eq!(
            media.files(),
            [
                "import/pending/Bar.S01E01.mkv".to_owned(),
                format!("{DARK} S01E01.mkv"),
                format!("{DARK} S01E02.mkv"),
                format!("{DARK} S01E03.mkv"),
            ]
        );
        assert_eq!(media.closed().len(), 1);

        // The next episodes are filed without any question.
        media.write("import/ready/series/Foo.S01E04.mkv");
        media.run_ok();
        assert!(media.path(&format!("{DARK} S01E04.mkv")).exists());
        assert_eq!(media.messenger.asked.borrow().len(), 2);
    }

    #[test]
    fn episode_that_arrives_later_joins_the_open_question() {
        let media = Media::new(&["series/Foo.S01E01.mkv"]);
        media.run_ok();
        media.write("import/ready/series/Foo.S01E02.mkv");
        media.run_ok();
        assert_eq!(media.messenger.asked.borrow().len(), 1);
        media.answer_ok(vec![text("Dark 2017")]);
        assert_eq!(media.files().len(), 2);
        assert!(media.state().pending.is_empty());
    }

    #[test]
    fn unnamed_series_are_never_grouped() {
        let media = Media::new(&["series/S01E01.mkv", "series/S01E02.mkv"]);
        media.run_ok();
        assert_eq!(media.messenger.asked.borrow().len(), 2);
        media.answer_ok(vec![reply(Some(100), "Dark 2017")]);
        assert_eq!(media.state().pending.len(), 1);
        assert!(media.state().known_series.is_empty());
    }

    #[test]
    fn restarted_program_does_not_ask_again() {
        let media = Media::new(&["films/matrix.mkv"]);
        media.run_ok(); // stopped here
        media.serve(vec![Some(vec![press(100, "0:0")])]);
        assert_eq!(media.messenger.asked.borrow().len(), 1);
        assert_eq!(media.files(), [format!("{MATRIX}.mkv")]);
    }

    #[test]
    fn unsent_question_is_sent_at_the_next_run() {
        let media = Media::new(&["films/matrix.mkv"]);
        media.messenger.broken.set(true);
        assert_eq!(media.run().unsent.len(), 1);
        assert_eq!(media.files(), ["import/pending/matrix.mkv"]);
        assert_eq!(media.state().pending[&0].message_id, None);
        media.messenger.broken.set(false);
        media.run_ok();
        assert_eq!(media.state().pending[&0].message_id, Some(100));
    }

    #[test]
    fn files_that_arrive_while_waiting_are_filed() {
        let media = Media::new(&["films/xyz.mkv"]);
        let arrived = Cell::new(false);
        // Nobody answers the first time, but a film arrives.
        let script = vec![Some(vec![]), Some(vec![text("Matrix Reloaded 2003")])];
        media.messenger.script.replace(script.into());
        media
            .import(|importer| {
                importer.serve(&media.messenger, &|| NOW, &|_| {}, &mut |_| {
                    if !arrived.replace(true) {
                        media.write("import/ready/films/Matrix.1999.mkv");
                    }
                })
            })
            .unwrap();
        // Filed first, before the answer.
        assert_eq!(media.messages()[0].2, "Matrix (1999)");
        assert_eq!(media.messages()[1].2, "Matrix Reloaded (2003)");
    }

    #[test]
    fn network_error_makes_a_pause() {
        let media = Media::new(&["films/matrix.mkv"]);
        let (success, pauses) = media.serve(vec![None, Some(vec![press(100, "0:0")])]);
        assert!(success);
        assert_eq!(pauses, [Duration::from_secs(60)]);
    }

    #[test]
    fn title_already_in_the_library_is_refused() {
        let media = Media::new(&["films/matrix.mkv"]);
        media.run_ok();
        media.write(&format!("{MATRIX}.mkv"));
        let content = media.read(&format!("{MATRIX}.mkv"));
        media.answer_ok(vec![press(100, "0:0")]);
        assert_eq!(
            media.files(),
            [
                "import/rejected/matrix.mkv".to_owned(),
                format!("{MATRIX}.mkv")
            ]
        );
        assert_eq!(media.read(&format!("{MATRIX}.mkv")), content);
        assert_eq!(
            media.closed(),
            [(
                100,
                "❌ Matrix (1999) : déjà dans la bibliothèque".to_owned()
            )]
        );
        assert_eq!(media.messages()[0].1, "Fichier refusé");
        assert!(media.state().pending.is_empty());
    }

    #[test]
    fn failed_move_keeps_the_question_open() {
        let media = Media::new(&["films/matrix.mkv"]);
        media.run_ok();
        fs::write(media.path("library"), "").unwrap(); // a file: nothing can be created inside
        let problems = media.answer(vec![press(100, "0:0")]);
        assert_eq!(problems.failures.len(), 1);
        assert!(media.closed().is_empty());
        assert_eq!(media.messages()[0].1, "Rangement impossible");

        fs::remove_file(media.path("library")).unwrap();
        media.answer_ok(vec![press(100, "0:0")]);
        assert_eq!(media.files(), [format!("{MATRIX}.mkv")]);
    }

    #[test]
    fn older_messages_are_not_answers() {
        let media = Media::new(&["films/xyz.mkv"]);
        media.messenger.old.replace(vec![text("Matrix 1999")]);
        media.run_ok();
        assert_eq!(media.files(), ["import/pending/xyz.mkv"]);
        assert_eq!(media.state().offset, 1);
        assert_eq!(media.state().offset_date, NOW);
    }

    #[test]
    fn old_position_is_forgotten() {
        // Two days, in seconds.
        for (age, expected) in [(172_799, 12), (172_800, 0)] {
            let media = Media::new(&["films/matrix.mkv"]);
            let state = State {
                offset: 12,
                offset_date: NOW - age,
                ..State::default()
            };
            state.save(&media.path("state.json")).unwrap();
            media.run_ok();
            assert_eq!(*media.messenger.offsets.borrow(), [expected]);
        }
    }
}
