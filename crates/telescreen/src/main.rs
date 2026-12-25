//! `telescreen`: watches the server all day, asleep almost all the time.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::thread::sleep;
use std::time::{Duration, Instant};

use lexopt::prelude::*;
use telescreen::{Actions, Message, Monitor, Outbox};

const HELP: &str = "\
Watch temperatures and memory, warn on Telegram, shut down before overheating damages the hardware

Usage: telescreen [OPTIONS]

Options:
      --allow-shutdown  Really power off when a temperature is critical (off by default)
      --dry-run         Print the messages, send nothing and never power off
      --status          Print the current values and exit
      --notif <PATH>    notif program [default: /usr/local/bin/notif]
      --root <PATH>     Where to look for the sensors, for tests [default: /]
  -h, --help            Print help
  -V, --version         Print version";

/// Longest pause while a message is waiting.
const OUTBOX_PAUSE: Duration = Duration::from_secs(10);
/// Time left to the last message before the shutdown.
const LAST_MESSAGE: Duration = Duration::from_secs(10);

#[derive(Debug, PartialEq, Eq)]
enum Mode {
    Watch,
    Status,
    Help,
    Version,
}

#[derive(Debug, PartialEq, Eq)]
struct Options {
    mode: Mode,
    allow_shutdown: bool,
    dry_run: bool,
    notif: PathBuf,
    root: PathBuf,
}

fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Options, lexopt::Error> {
    let mut options = Options {
        mode: Mode::Watch,
        allow_shutdown: false,
        dry_run: false,
        notif: "/usr/local/bin/notif".into(),
        root: "/".into(),
    };
    let mut parser = lexopt::Parser::from_args(args);
    while let Some(arg) = parser.next()? {
        match arg {
            Long("allow-shutdown") => options.allow_shutdown = true,
            Long("dry-run") => options.dry_run = true,
            Long("status") => options.mode = Mode::Status,
            Long("notif") => options.notif = parser.value()?.into(),
            Long("root") => options.root = parser.value()?.into(),
            Short('h') | Long("help") => options.mode = Mode::Help,
            Short('V') | Long("version") => options.mode = Mode::Version,
            _ => return Err(arg.unexpected()),
        }
    }
    Ok(options)
}

/// The real world, except in a dry run.
struct Server {
    outbox: Outbox,
    start: Instant,
    dry_run: bool,
    /// False with a fake root: a test must never stop the machine it runs on.
    is_real: bool,
}

impl Actions for Server {
    fn send(&mut self, message: Message) {
        if self.dry_run {
            let Message {
                priority,
                title,
                text,
            } = message;
            println!("[{}] {title} | {text}", priority.as_str());
        } else {
            self.outbox.push(message);
        }
    }

    fn power_off(&mut self) -> io::Result<()> {
        // Give the last message a chance to leave, but never let a broken network
        // prevent the shutdown.
        let deadline = Instant::now() + LAST_MESSAGE;
        while !self.outbox.is_empty() && Instant::now() < deadline {
            self.outbox.poll(self.start.elapsed());
            sleep(Duration::from_millis(100));
        }

        if self.dry_run || !self.is_real {
            println!("shutdown skipped");
            return Ok(());
        }
        let status = Command::new("systemctl").arg("poweroff").status()?;
        if status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!("systemctl poweroff: {status}")))
        }
    }
}

fn main() -> ExitCode {
    let options = match parse(std::env::args_os().skip(1)) {
        Ok(options) => options,
        Err(err) => {
            eprintln!("error: {err}");
            return ExitCode::from(2);
        }
    };

    match options.mode {
        Mode::Help => println!("{HELP}"),
        Mode::Version => println!("telescreen {}", env!("CARGO_PKG_VERSION")),
        Mode::Status => return status(options),
        Mode::Watch => watch(options),
    }
    ExitCode::SUCCESS
}

fn server(options: &Options, dry_run: bool) -> Server {
    Server {
        outbox: Outbox::new(&options.notif),
        start: Instant::now(),
        dry_run,
        is_real: options.root == Path::new("/"),
    }
}

/// Prints the values once. Missing sensors are printed too, not sent.
fn status(options: Options) -> ExitCode {
    let mut server = server(&options, true);
    let status = Monitor::new(&options.root, false, &mut server).status();
    if status.is_empty() {
        return ExitCode::FAILURE;
    }
    println!("{status}");
    ExitCode::SUCCESS
}

/// Never returns: systemd stops the program.
// `!` is the type of a function that never returns.
fn watch(options: Options) -> ! {
    let mut server = server(&options, options.dry_run);
    let mut monitor = Monitor::new(&options.root, options.allow_shutdown, &mut server);
    loop {
        // Instant only goes forward: changing the clock of the machine has no effect.
        let mut pause = monitor.tick(server.start.elapsed(), &mut server);
        server.outbox.poll(server.start.elapsed());
        if !server.outbox.is_empty() {
            pause = pause.min(OUTBOX_PAUSE);
        }
        sleep(pause);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_all(args: &[&str]) -> Result<Options, lexopt::Error> {
        parse(args.iter().map(OsString::from))
    }

    #[test]
    fn shutdown_is_off_by_default() {
        assert_eq!(
            parse_all(&[]).unwrap(),
            Options {
                mode: Mode::Watch,
                allow_shutdown: false,
                dry_run: false,
                notif: "/usr/local/bin/notif".into(),
                root: "/".into(),
            }
        );
    }

    #[test]
    fn every_option_is_read() {
        let args = [
            "--allow-shutdown",
            "--dry-run",
            "--status",
            "--notif",
            "n",
            "--root=r",
        ];
        assert_eq!(
            parse_all(&args).unwrap(),
            Options {
                mode: Mode::Status,
                allow_shutdown: true,
                dry_run: true,
                notif: "n".into(),
                root: "r".into(),
            }
        );
    }

    #[test]
    fn wrong_options_are_rejected() {
        assert!(parse_all(&["--unknown"]).is_err());
        assert!(parse_all(&["extra"]).is_err());
        assert!(parse_all(&["--root"]).is_err());
    }

    #[test]
    fn only_the_real_root_can_be_powered_off() {
        let real = parse_all(&[]).unwrap();
        assert!(server(&real, false).is_real);
        let fake = parse_all(&["--root", "/tmp/fake"]).unwrap();
        assert!(!server(&fake, false).is_real);
    }
}
