//! `smart-scan` command-line tool: check the disks and send alerts when one starts to fail.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use notif::{Notification, TelegramClient};
use smart_scan::{Reading, Smartctl, State, evaluate, recap};

#[derive(Debug, Parser)]
#[command(
    name = "smart-scan",
    version,
    about = "Warn when a disk starts to fail"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, clap::Subcommand)]
enum Command {
    /// Compare the disks with the previous run and send an alert for every new problem
    Check(ScanArgs),
    /// Send a summary of every disk; does not change the saved values
    Recap(ScanArgs),
}

#[derive(Debug, clap::Args)]
struct ScanArgs {
    /// File that remembers the previous values
    #[arg(
        long,
        value_name = "PATH",
        default_value = "/var/lib/smart-scan/state.json"
    )]
    state: PathBuf,
    /// smartctl program to run
    #[arg(long, value_name = "PATH", default_value = "smartctl")]
    smartctl: PathBuf,
    /// Print the messages instead of sending them, and do not write the state
    #[arg(long)]
    dry_run: bool,
}

/// Errors of the binary: the ones of the two libraries it uses.
#[derive(Debug, thiserror::Error)]
enum CliError {
    #[error(transparent)]
    SmartScan(#[from] smart_scan::Error),
    #[error(transparent)]
    Notif(#[from] notif::Error),
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {}", report(&err));
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<(), CliError> {
    match cli.command {
        Command::Check(args) => check(&args),
        Command::Recap(args) => send_recap(&args),
    }
}

fn check(args: &ScanArgs) -> Result<(), CliError> {
    let old = State::load(&args.state)?;
    let readings = read_disks(&Smartctl::new(&args.smartctl))?;
    let (new, alerts) = evaluate(&old, &readings);

    if args.dry_run {
        println!("{}", describe(&alerts));
        return Ok(());
    }

    send(&alerts)?;
    // Last on purpose: if an alert could not be sent, `?` has already returned,
    // the state is not saved and the next run finds the same problems again.
    new.save(&args.state)?;
    Ok(())
}

fn send_recap(args: &ScanArgs) -> Result<(), CliError> {
    let state = State::load(&args.state)?;
    let readings = read_disks(&Smartctl::new(&args.smartctl))?;
    let messages = [recap(&state, &readings)];

    if args.dry_run {
        println!("{}", describe(&messages));
        return Ok(());
    }
    send(&messages)
}

/// Sends every message to Telegram, stopping at the first failure.
fn send(messages: &[Notification]) -> Result<(), CliError> {
    // Created even when there is nothing to send: a missing token must be noticed today,
    // not on the day a disk fails.
    let client = TelegramClient::from_env()?;
    let hostname = gethostname::gethostname().to_string_lossy().into_owned();
    for message in messages {
        client.send(message, &hostname)?;
    }
    Ok(())
}

/// Reads every disk. One that cannot be read does not prevent reading the others.
fn read_disks(smartctl: &Smartctl) -> Result<Vec<Reading>, CliError> {
    let mut readings = Vec::new();
    for device in smartctl.scan()? {
        let report = match smartctl.read(&device) {
            Ok(disk) => Some(disk),
            Err(err) => {
                // stderr: systemd keeps it in the journal.
                eprintln!("{device}: {}", report(&err));
                None
            }
        };
        readings.push(Reading { device, report });
    }
    Ok(readings)
}

/// One line per alert, for --dry-run.
fn describe(alerts: &[Notification]) -> String {
    if alerts.is_empty() {
        return "no alert".to_owned();
    }
    alerts
        .iter()
        .map(|a| format!("[{}] {}: {}", a.priority, a.title, a.message))
        .collect::<Vec<_>>()
        .join("\n")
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
    use notif::Priority;

    use super::*;

    fn parse_check(args: &[&str]) -> Result<ScanArgs, clap::Error> {
        let cli = Cli::try_parse_from([&["smart-scan", "check"], args].concat())?;
        match cli.command {
            Command::Check(args) => Ok(args),
            Command::Recap(_) => panic!("expected the check command"),
        }
    }

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn check_has_defaults() {
        let args = parse_check(&[]).unwrap();
        assert_eq!(args.state, Path::new("/var/lib/smart-scan/state.json"));
        assert_eq!(args.smartctl, Path::new("smartctl"));
        assert!(!args.dry_run);
    }

    #[test]
    fn check_accepts_every_option() {
        let args = parse_check(&["--state", "s.json", "--smartctl", "/opt/s", "--dry-run"]);
        let args = args.unwrap();
        assert_eq!(args.state, Path::new("s.json"));
        assert_eq!(args.smartctl, Path::new("/opt/s"));
        assert!(args.dry_run);
    }

    #[test]
    fn recap_has_the_same_options() {
        let cli = Cli::try_parse_from(["smart-scan", "recap", "--state", "s.json", "--dry-run"]);
        let Command::Recap(args) = cli.unwrap().command else {
            panic!("expected the recap command");
        };
        assert_eq!(args.state, Path::new("s.json"));
        assert!(args.dry_run);
    }

    #[test]
    fn unknown_option_is_rejected() {
        assert!(parse_check(&["--force"]).is_err());
    }

    #[test]
    fn describe_says_when_there_is_no_alert() {
        assert_eq!(describe(&[]), "no alert");
    }

    #[test]
    fn describe_prints_one_line_per_alert() {
        let alerts = [
            Notification::new("A", "first").with_priority(Priority::Critical),
            Notification::new("B", "second"),
        ];
        assert_eq!(describe(&alerts), "[critical] A: first\n[info] B: second");
    }

    #[test]
    fn report_joins_error_and_sources() {
        let err = smart_scan::Error::Launch(std::io::Error::other("inner"));
        assert_eq!(report(&err), "could not run smartctl: inner");
    }
}
