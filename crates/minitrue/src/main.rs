//! `minitrue` command-line tool: file the finished films and series into the library.

use std::path::PathBuf;
use std::process::ExitCode;
use std::thread::sleep;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use clap::Parser;
use minitrue::{Importer, Messenger, Problems, TmdbClient};
use notif::{Answer, Choice, Notification, TelegramClient};

#[derive(Debug, Parser)]
#[command(
    name = "minitrue",
    version,
    about = "File films and series under names Jellyfin recognises"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, clap::Subcommand)]
enum Command {
    /// File the items of <MEDIA>/import/ready; only shows what would be done without --apply
    Import(ImportArgs),
}

#[derive(Debug, clap::Args)]
struct ImportArgs {
    /// Folder that contains `import` and `library`
    #[arg(long, value_name = "PATH", default_value = "/srv/media")]
    media: PathBuf,
    /// File that remembers the waiting items and the import dates
    #[arg(
        long,
        value_name = "PATH",
        default_value = "/var/lib/minitrue/state.json"
    )]
    state: PathBuf,
    /// Really move the files and send the messages
    #[arg(long)]
    apply: bool,
    /// Do one pass and exit, even if questions are waiting for an answer
    #[arg(long, requires = "apply")]
    no_wait: bool,
    /// Address of TMDB, for the tests
    #[arg(long, value_name = "URL", hide = true, default_value = minitrue::DEFAULT_API_BASE)]
    tmdb_api: String,
    /// Address of Telegram, for the tests
    #[arg(long, value_name = "URL", hide = true, default_value = notif::DEFAULT_API_BASE)]
    telegram_api: String,
}

/// Errors of the binary: the ones of the two libraries it uses.
#[derive(Debug, thiserror::Error)]
enum CliError {
    #[error(transparent)]
    Minitrue(#[from] minitrue::Error),
    #[error(transparent)]
    Notif(#[from] notif::Error),
}

/// Sends the messages with the name of this machine.
struct Telegram {
    client: TelegramClient,
    hostname: String,
}

impl Messenger for Telegram {
    fn send(&self, notification: &Notification) -> Result<(), notif::Error> {
        self.client.send(notification, &self.hostname)
    }

    fn ask(&self, notification: &Notification, choices: &[Choice]) -> Result<i64, notif::Error> {
        self.client.ask(notification, &self.hostname, choices)
    }

    fn ask_text(&self, notification: &Notification, example: &str) -> Result<i64, notif::Error> {
        self.client.ask_text(notification, &self.hostname, example)
    }

    fn answers(&self, offset: i64, wait: Duration) -> Result<(i64, Vec<Answer>), notif::Error> {
        self.client.answers(offset, wait)
    }

    fn close(&self, message_id: i64, text: &str) -> Result<(), notif::Error> {
        self.client.close(message_id, text)
    }
}

fn main() -> ExitCode {
    let Command::Import(args) = Cli::parse().command;
    match import(&args) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(err) => {
            eprintln!("error: {}", report(&err));
            ExitCode::FAILURE
        }
    }
}

/// Returns false when at least one item could not be handled.
fn import(args: &ImportArgs) -> Result<bool, CliError> {
    let catalogue = TmdbClient::from_env()?.with_api_base(&args.tmdb_api);
    let importer = Importer {
        media: &args.media,
        state: &args.state,
        catalogue: &catalogue,
    };

    if !args.apply {
        let (lines, problems) = importer.preview()?;
        for line in lines {
            println!("{line}");
        }
        eprint!("{}", describe(&problems));
        return Ok(problems.failures.is_empty());
    }

    // Before any move: a missing setting must not be discovered halfway.
    let telegram = Telegram {
        client: TelegramClient::from_env()?.with_api_base(&args.telegram_api),
        hostname: gethostname::gethostname().to_string_lossy().into_owned(),
    };
    if args.no_wait {
        eprint!(
            "{}",
            describe(&importer.read_answers(&telegram, now(), Duration::ZERO)?)
        );
        let problems = importer.run(&telegram, now())?;
        eprint!("{}", describe(&problems));
        return Ok(problems.failures.is_empty());
    }

    // The same problem comes back every minute while a question is waiting: written once.
    let mut last = String::new();
    let mut report = |problems: &Problems| {
        let text = describe(problems);
        if text != last {
            eprint!("{text}");
            last = text;
        }
    };
    Ok(importer.serve(&telegram, &now, &sleep, &mut report)?)
}

/// One line per problem. Goes to stderr: systemd keeps it in the journal.
fn describe(problems: &Problems) -> String {
    let mut text = String::new();
    for (path, err) in &problems.failures {
        text.push_str(&format!("error: {}: {}\n", path.display(), report(err)));
    }
    for err in &problems.unsent {
        text.push_str(&format!("warning: message not sent: {}\n", report(err)));
    }
    if let Some(err) = &problems.unread {
        text.push_str(&format!("warning: answers not read: {}\n", report(err)));
    }
    text
}

fn now() -> u64 {
    // An error means a clock set before 1970.
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// The error message followed by every underlying cause.
fn report(err: &dyn std::error::Error) -> String {
    let mut text = err.to_string();
    let mut source = err.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use clap::CommandFactory;

    use super::*;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn defaults_only_simulate() {
        let cli = Cli::try_parse_from(["minitrue", "import"]).unwrap();
        let Command::Import(args) = cli.command;
        assert_eq!(args.media, Path::new("/srv/media"));
        assert_eq!(args.state, Path::new("/var/lib/minitrue/state.json"));
        assert!(!args.apply);
        assert!(!args.no_wait);
    }

    #[test]
    fn no_wait_needs_apply() {
        assert!(Cli::try_parse_from(["minitrue", "import", "--no-wait"]).is_err());
        assert!(Cli::try_parse_from(["minitrue", "import", "--no-wait", "--apply"]).is_ok());
    }

    #[test]
    fn describe_gives_one_line_per_problem() {
        let failure = minitrue::Error::ReadFolder(std::io::Error::other("inner"));
        let problems = Problems {
            failures: vec![("a".into(), failure)],
            unsent: vec![notif::Error::InvalidAnswer],
            unread: Some(notif::Error::InvalidAnswer),
        };
        assert_eq!(
            describe(&problems),
            "error: a: could not read the folder: inner\n\
             warning: message not sent: telegram sent an unexpected answer\n\
             warning: answers not read: telegram sent an unexpected answer\n"
        );
        assert_eq!(describe(&Problems::default()), "");
    }

    #[test]
    fn report_joins_error_and_sources() {
        let err = minitrue::Error::ReadFolder(std::io::Error::other("inner"));
        assert_eq!(report(&err), "could not read the folder: inner");
    }
}
