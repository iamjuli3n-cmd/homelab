//! `notif` command-line tool: send a homelab alert from a shell script, cron job or systemd unit.

use std::io::Read;
use std::process::ExitCode;

use clap::Parser;
use notif::{Notification, Priority, TelegramClient};

// clap reads these structs at compile time (derive macro) and generates the parser,
// the --help text (from the /// comments) and the error messages.
#[derive(Debug, Parser)]
#[command(name = "notif", version, about = "Send homelab alerts to Telegram")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, clap::Subcommand)]
enum Command {
    /// Send one notification
    Send(SendArgs), // enum variant carrying data: like a sealed class with one field in Java
}

#[derive(Debug, clap::Args)]
struct SendArgs {
    /// Priority: info, warning or critical
    // clap parses it with Priority's FromStr from #2; an invalid value is rejected before run().
    #[arg(short, long, default_value = "info")]
    priority: Priority,
    /// Short title, e.g. "Disk sdb"
    title: String,
    /// Message body, or - to read it from standard input
    message: String,
}

/// Errors of the binary.
#[derive(Debug, thiserror::Error)]
enum CliError {
    // transparent: same message and source as the wrapped notif::Error.
    // #[from] generates From<notif::Error>, which is what lets `?` convert it automatically.
    #[error(transparent)]
    Notif(#[from] notif::Error),

    #[error("could not read the message from standard input")]
    Stdin(#[source] std::io::Error),

    #[error("the message is empty")]
    EmptyMessage,
}

fn main() -> ExitCode {
    // On bad arguments, parse() prints clap's message and exits with code 2 by itself.
    let cli = Cli::parse();

    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {}", report(&err)); // stderr: stdout stays clean for scripts
            ExitCode::FAILURE // exit code 1
        }
    }
}

fn run(cli: Cli) -> Result<(), CliError> {
    // Irrefutable pattern: Command has a single variant, so no `match` is needed (yet).
    let Command::Send(args) = cli.command;

    let message = resolve_message(&args.message, std::io::stdin())?;
    let client = TelegramClient::from_env()?; // notif::Error -> CliError via #[from]
    // The OS returns an OsString (may not be UTF-8); to_string_lossy replaces invalid bytes.
    let hostname = gethostname::gethostname().to_string_lossy().into_owned();
    // title and message are moved into the notification: no copy.
    let notification = Notification::new(args.title, message).with_priority(args.priority);

    client.send(&notification, &hostname)?;
    Ok(())
}

/// Returns the message to send: `arg` itself, or everything read from `input` when `arg` is "-".
// `impl Read` accepts anything readable: the real stdin here, a plain byte slice in tests.
fn resolve_message(arg: &str, mut input: impl Read) -> Result<String, CliError> {
    let mut text = String::new();
    if arg == "-" {
        // Reads until end of input; fails if the bytes are not valid UTF-8.
        input.read_to_string(&mut text).map_err(CliError::Stdin)?;
    } else {
        text.push_str(arg);
    }

    // Only the end is trimmed: leading spaces keep command output aligned.
    let message = text.trim_end();
    if message.is_empty() {
        return Err(CliError::EmptyMessage);
    }
    Ok(message.to_owned()) // `message` borrows `text`, which dies here: return an owned copy
}

/// The error message followed by every underlying cause, e.g.
/// `request to telegram failed: error sending request: connection refused`.
// &dyn Error: a trait object, any error type works (like an interface reference in Java).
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
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn cli_definition_is_valid() {
        // Catches clap misconfigurations (duplicate flags...) at test time instead of at run time.
        Cli::command().debug_assert();
    }

    #[test]
    fn send_defaults_to_info() {
        let cli = Cli::try_parse_from(["notif", "send", "Disk", "sdb failing"]).unwrap();
        let Command::Send(args) = cli.command;
        assert_eq!(args.priority, Priority::Info);
        assert_eq!(args.title, "Disk");
        assert_eq!(args.message, "sdb failing");
    }

    #[test]
    fn short_priority_flag() {
        let cli = Cli::try_parse_from(["notif", "send", "-p", "critical", "Disk", "x"]).unwrap();
        let Command::Send(args) = cli.command;
        assert_eq!(args.priority, Priority::Critical);
    }

    #[test]
    fn long_priority_flag_ignores_case() {
        let cli =
            Cli::try_parse_from(["notif", "send", "--priority", "WARNING", "Disk", "x"]).unwrap();
        let Command::Send(args) = cli.command;
        assert_eq!(args.priority, Priority::Warning);
    }

    #[test]
    fn unknown_priority_is_rejected() {
        assert!(Cli::try_parse_from(["notif", "send", "-p", "urgent", "Disk", "x"]).is_err());
    }

    #[test]
    fn message_is_required() {
        assert!(Cli::try_parse_from(["notif", "send", "Disk"]).is_err());
    }

    /// Reader that fails the test if it is ever used.
    struct MustNotRead;

    impl Read for MustNotRead {
        fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
            panic!("input must not be read when the message is given as an argument");
        }
    }

    #[test]
    fn message_argument_is_used_without_reading_input() {
        assert_eq!(resolve_message("hello", MustNotRead).unwrap(), "hello");
    }

    #[test]
    fn message_argument_is_trimmed_at_the_end() {
        let message = resolve_message("hello  \n", "".as_bytes()).unwrap();
        assert_eq!(message, "hello");
    }

    #[test]
    fn dash_reads_all_lines_from_input() {
        let message = resolve_message("-", "line 1\nline 2\n".as_bytes()).unwrap();
        assert_eq!(message, "line 1\nline 2");
    }

    #[test]
    fn leading_whitespace_is_kept() {
        let message = resolve_message("-", "  indented\n".as_bytes()).unwrap();
        assert_eq!(message, "  indented");
    }

    #[test]
    fn empty_input_is_rejected() {
        let result = resolve_message("-", "".as_bytes());
        assert!(matches!(result, Err(CliError::EmptyMessage)));
    }

    #[test]
    fn blank_input_is_rejected() {
        let result = resolve_message("-", " \n\t\n".as_bytes());
        assert!(matches!(result, Err(CliError::EmptyMessage)));
    }

    #[test]
    fn empty_argument_is_rejected() {
        let result = resolve_message("", "".as_bytes());
        assert!(matches!(result, Err(CliError::EmptyMessage)));
    }

    #[test]
    fn invalid_utf8_input_is_a_stdin_error() {
        let result = resolve_message("-", [0xff, 0xfe].as_slice());
        assert!(matches!(result, Err(CliError::Stdin(_))));
    }

    #[test]
    fn report_joins_error_and_sources() {
        #[derive(Debug, thiserror::Error)]
        #[error("inner")]
        struct Inner;

        #[derive(Debug, thiserror::Error)]
        #[error("outer")]
        struct Outer(#[source] Inner);

        assert_eq!(report(&Outer(Inner)), "outer: inner");
    }
}
