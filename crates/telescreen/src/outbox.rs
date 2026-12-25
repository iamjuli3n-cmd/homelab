use std::collections::VecDeque;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

/// Messages kept while Telegram cannot be reached.
const MAX_WAITING: usize = 20;
/// Time between two tries after a failure.
const RETRY_AFTER: Duration = Duration::from_secs(60);

/// How urgent a message is, as understood by `notif`.
// Not the type of the notif library: depending on it would bring its network code with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Priority {
    /// Delivered silently.
    Info,
    /// Needs attention soon.
    Warning,
    /// Needs attention now.
    Critical,
}

impl Priority {
    /// Value of the `--priority` option of `notif`.
    pub fn as_str(self) -> &'static str {
        match self {
            Priority::Info => "info",
            Priority::Warning => "warning",
            Priority::Critical => "critical",
        }
    }
}

/// A message for the people who look after the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// How urgent it is.
    pub priority: Priority,
    /// Short summary.
    pub title: String,
    /// Details.
    pub text: String,
}

/// Messages waiting to be sent, one at a time, without ever blocking the measurements.
#[derive(Debug)]
pub struct Outbox {
    program: PathBuf,
    /// While `running` is set, the first message is the one being sent.
    queue: VecDeque<Message>,
    running: Option<Child>,
    retry_at: Duration,
}

impl Outbox {
    /// `program`: the `notif` executable.
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            queue: VecDeque::new(),
            running: None,
            retry_at: Duration::ZERO,
        }
    }

    /// Adds a message. A critical one goes ahead of the others and does not wait for the next try.
    pub fn push(&mut self, message: Message) {
        if message.priority == Priority::Critical {
            self.retry_at = Duration::ZERO;
            self.insert_after_criticals(message);
        } else {
            self.queue.push_back(message);
        }
        if self.queue.len() > MAX_WAITING {
            self.drop_oldest();
        }
    }

    /// Looks at the running `notif`, then starts the next one if possible. Never waits.
    /// `now`: time since the program started.
    pub fn poll(&mut self, now: Duration) {
        // take() moves the child out and leaves None: put back below if it is still running.
        if let Some(mut child) = self.running.take() {
            match child.try_wait() {
                Ok(None) => {
                    self.running = Some(child);
                    return;
                }
                Ok(Some(status)) if status.success() => {
                    self.queue.pop_front();
                }
                Ok(Some(status)) => self.failed(now, &format!("notif failed: {status}")),
                Err(err) => self.failed(now, &format!("could not follow notif: {err}")),
            }
        }

        if now < self.retry_at {
            return;
        }
        let Some(message) = self.queue.front() else {
            return;
        };
        match self.start(message) {
            Ok(child) => self.running = Some(child),
            Err(err) => self.failed(now, &format!("could not run notif: {err}")),
        }
    }

    /// Nothing waiting and nothing being sent.
    // The message being sent stays in the queue until it succeeds, so the queue is enough.
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// Starts `notif`, which finds its settings in the environment it inherits.
    fn start(&self, message: &Message) -> std::io::Result<Child> {
        // No shell: the texts are passed as is. `--` protects a title starting with a dash.
        Command::new(&self.program)
            .args(["send", "--priority", message.priority.as_str(), "--"])
            .args([&message.title, &message.text])
            .stdin(Stdio::null())
            .spawn()
    }

    /// Keeps the first message for a later try.
    fn failed(&mut self, now: Duration, reason: &str) {
        eprintln!("{reason}");
        self.retry_at = now + RETRY_AFTER;

        // A critical message may have arrived meanwhile: it goes first, without waiting.
        let critical_is_next = self
            .queue
            .get(1)
            .is_some_and(|m| m.priority == Priority::Critical);
        if critical_is_next
            && let Some(message) = self
                .queue
                .pop_front_if(|m| m.priority != Priority::Critical)
        {
            self.insert_after_criticals(message);
            self.retry_at = now;
        }
    }

    /// Ahead of the other messages, but behind the one being sent and the older critical ones.
    fn insert_after_criticals(&mut self, message: Message) {
        let first = self.first_waiting();
        let criticals = self
            .queue
            .iter()
            .skip(first)
            .take_while(|m| m.priority == Priority::Critical)
            .count();
        self.queue.insert(first + criticals, message);
    }

    fn drop_oldest(&mut self) {
        let oldest = (self.first_waiting()..self.queue.len())
            .find(|&i| self.queue[i].priority != Priority::Critical);
        if let Some(message) = oldest.and_then(|i| self.queue.remove(i)) {
            eprintln!("too many messages waiting, dropped: {}", message.title);
        }
    }

    /// Position of the first message that is not being sent.
    fn first_waiting(&self) -> usize {
        usize::from(self.running.is_some()) // true gives 1, false gives 0
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Mutex, MutexGuard, PoisonError};

    use super::*;

    /// One test at a time writes scripts or starts programs: Linux refuses to run a script that
    /// another process, started at the same moment, still holds open for writing.
    fn lock() -> MutexGuard<'static, ()> {
        static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
        ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn message(priority: Priority, title: &str) -> Message {
        Message {
            priority,
            title: title.to_owned(),
            text: "text".to_owned(),
        }
    }

    fn titles(outbox: &Outbox) -> Vec<&str> {
        outbox.queue.iter().map(|m| m.title.as_str()).collect()
    }

    fn seconds(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    #[test]
    fn new_outbox_is_empty_and_does_nothing() {
        let mut outbox = Outbox::new("definitely-not-a-program");
        outbox.poll(seconds(0));
        assert!(outbox.is_empty());
        assert_eq!(outbox.retry_at, seconds(0)); // nothing was tried
    }

    #[test]
    fn missing_program_is_retried_every_minute() {
        let _guard = lock();
        let mut outbox = Outbox::new("definitely-not-a-program");
        outbox.push(message(Priority::Warning, "a"));

        outbox.poll(seconds(0));
        assert_eq!(titles(&outbox), ["a"]);
        assert_eq!(outbox.retry_at, seconds(60));

        outbox.poll(seconds(59));
        assert_eq!(outbox.retry_at, seconds(60)); // unchanged: no try

        outbox.poll(seconds(60));
        assert_eq!(outbox.retry_at, seconds(120)); // tried again
    }

    #[test]
    fn new_message_does_not_shorten_the_wait() {
        let _guard = lock();
        let mut outbox = Outbox::new("definitely-not-a-program");
        outbox.push(message(Priority::Info, "a"));
        outbox.poll(seconds(0));
        outbox.push(message(Priority::Warning, "b"));
        assert_eq!(outbox.retry_at, seconds(60));
        assert_eq!(titles(&outbox), ["a", "b"]);
    }

    #[test]
    fn critical_message_goes_first_without_waiting() {
        let _guard = lock();
        let mut outbox = Outbox::new("definitely-not-a-program");
        outbox.push(message(Priority::Info, "a"));
        outbox.push(message(Priority::Warning, "b"));
        outbox.poll(seconds(0));

        outbox.push(message(Priority::Critical, "c1"));
        outbox.push(message(Priority::Critical, "c2"));
        assert_eq!(titles(&outbox), ["c1", "c2", "a", "b"]);

        outbox.poll(seconds(10));
        assert_eq!(outbox.retry_at, seconds(70)); // tried at 10 s, not at 60 s
        assert_eq!(titles(&outbox), ["c1", "c2", "a", "b"]);
    }

    #[test]
    fn too_many_messages_drop_the_oldest_but_never_a_critical_one() {
        let mut outbox = Outbox::new("definitely-not-a-program");
        outbox.push(message(Priority::Critical, "critical"));
        for i in 1..=24 {
            outbox.push(message(Priority::Info, &i.to_string()));
        }
        let titles = titles(&outbox);
        assert_eq!(titles.len(), 20);
        assert_eq!(titles[..2], ["critical", "6"]);
        assert_eq!(titles[19], "24");
    }

    #[test]
    fn priorities_have_the_names_used_by_notif() {
        assert_eq!(Priority::Info.as_str(), "info");
        assert_eq!(Priority::Warning.as_str(), "warning");
        assert_eq!(Priority::Critical.as_str(), "critical");
    }

    // The fake notif is a shell script: these tests run on Linux, so in CI.
    #[cfg(unix)]
    mod with_fake_notif {
        use std::fs;
        use std::os::unix::fs::PermissionsExt;
        use std::thread::sleep;
        use std::time::Instant;

        use tempfile::TempDir;

        use super::*;

        /// `script` can use `$dir`, the directory of the fake notif.
        fn fake_notif(script: &str) -> (TempDir, Outbox) {
            let dir = tempfile::tempdir().unwrap();
            let program = dir.path().join("notif");
            fs::write(&program, format!("#!/bin/sh\ndir=${{0%/*}}\n{script}\n")).unwrap();
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
            let outbox = Outbox::new(program);
            (dir, outbox)
        }

        /// Polls until the condition is true, at most 5 seconds.
        fn poll_until(outbox: &mut Outbox, now: Duration, done: impl Fn(&Outbox) -> bool) {
            let start = Instant::now();
            loop {
                outbox.poll(now);
                if done(outbox) {
                    return;
                }
                assert!(start.elapsed() < seconds(5), "notif took too long");
                sleep(Duration::from_millis(5));
            }
        }

        fn read(dir: &TempDir, name: &str) -> String {
            fs::read_to_string(dir.path().join(name)).unwrap_or_default()
        }

        #[test]
        fn arguments_are_passed_unchanged() {
            let _guard = lock();
            let (dir, mut outbox) = fake_notif(r#"printf '[%s]' "$@" > "$dir/args""#);
            outbox.push(Message {
                priority: Priority::Warning,
                title: "-Disque \"A\"".to_owned(),
                text: "trop  chaud : $HOME 'été'".to_owned(),
            });
            poll_until(&mut outbox, seconds(0), Outbox::is_empty);
            assert_eq!(
                read(&dir, "args"),
                "[send][--priority][warning][--][-Disque \"A\"][trop  chaud : $HOME 'été']"
            );
        }

        #[test]
        fn failed_message_is_sent_again_once() {
            let _guard = lock();
            let (dir, mut outbox) = fake_notif(
                r#"if [ ! -e "$dir/failed" ]; then touch "$dir/failed"; exit 1; fi
echo sent >> "$dir/log""#,
            );
            outbox.push(message(Priority::Info, "a"));
            poll_until(&mut outbox, seconds(0), |o| o.retry_at == seconds(60));
            assert_eq!(titles(&outbox), ["a"]);

            poll_until(&mut outbox, seconds(60), Outbox::is_empty);
            assert_eq!(read(&dir, "log"), "sent\n");
        }

        /// Notes its title, then waits for a file named `go`, at most 5 seconds.
        const SLOW: &str = r#"echo "$5" >> "$dir/log"
i=0
while [ ! -e "$dir/go" ] && [ $i -lt 250 ]; do sleep 0.02; i=$((i + 1)); done
exit "$(cat "$dir/go")""#;

        #[test]
        fn slow_program_blocks_nothing_and_runs_alone() {
            let _guard = lock();
            let (dir, mut outbox) = fake_notif(SLOW);
            outbox.push(message(Priority::Info, "a"));
            outbox.push(message(Priority::Info, "b"));

            let start = Instant::now();
            poll_until(&mut outbox, seconds(0), |_| read(&dir, "log") == "a\n");
            for _ in 0..10 {
                outbox.poll(seconds(0));
            }
            assert!(start.elapsed() < seconds(4));
            assert_eq!(read(&dir, "log"), "a\n"); // b has not started
            assert_eq!(titles(&outbox), ["a", "b"]);

            fs::write(dir.path().join("go"), "0").unwrap();
            poll_until(&mut outbox, seconds(0), Outbox::is_empty);
            assert_eq!(read(&dir, "log"), "a\nb\n");
        }

        #[test]
        fn critical_message_is_next_even_if_the_current_one_fails() {
            let _guard = lock();
            let (dir, mut outbox) = fake_notif(SLOW);
            outbox.push(message(Priority::Info, "a"));
            poll_until(&mut outbox, seconds(0), |_| read(&dir, "log") == "a\n");

            outbox.push(message(Priority::Critical, "c"));
            assert_eq!(titles(&outbox), ["a", "c"]); // a is being sent, it stays first

            fs::write(dir.path().join("go"), "1").unwrap();
            // Same instant: c starts as soon as a has failed, without waiting a minute.
            poll_until(&mut outbox, seconds(0), |_| read(&dir, "log") == "a\nc\n");
            assert_eq!(titles(&outbox), ["c", "a"]);
        }

        #[test]
        fn message_being_sent_is_never_dropped() {
            let _guard = lock();
            let (dir, mut outbox) = fake_notif(SLOW);
            outbox.push(message(Priority::Info, "sending"));
            outbox.poll(seconds(0));
            for i in 1..=20 {
                outbox.push(message(Priority::Info, &i.to_string()));
            }
            assert_eq!(titles(&outbox)[..2], ["sending", "2"]);
            fs::write(dir.path().join("go"), "0").unwrap();
        }
    }
}
