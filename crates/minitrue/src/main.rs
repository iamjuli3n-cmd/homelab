//! `minitrue` command-line tool: file the finished films and series into the library.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::Parser;
use minitrue::{Importer, Messenger, Problems, TmdbClient};
use notif::{Notification, TelegramClient};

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

    let problems = if args.apply {
        // Before any move: a missing setting must not be discovered halfway.
        let telegram = Telegram {
            client: TelegramClient::from_env()?.with_api_base(&args.telegram_api),
            hostname: gethostname::gethostname().to_string_lossy().into_owned(),
        };
        importer.run(&telegram, now())?
    } else {
        let (lines, problems) = importer.preview()?;
        for line in lines {
            println!("{line}");
        }
        problems
    };
    print(&problems);
    Ok(problems.failures.is_empty())
}

/// stderr: systemd keeps it in the journal.
fn print(problems: &Problems) {
    for (path, err) in &problems.failures {
        eprintln!("error: {}: {}", path.display(), report(err));
    }
    for err in &problems.unsent {
        eprintln!("warning: message not sent: {}", report(err));
    }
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
    }

    #[test]
    fn report_joins_error_and_sources() {
        let err = minitrue::Error::ReadFolder(std::io::Error::other("inner"));
        assert_eq!(report(&err), "could not read the folder: inner");
    }
}
