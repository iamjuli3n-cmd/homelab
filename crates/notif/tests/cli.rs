//! Runs the real `notif` executable, as a shell script would. No network: it fails before sending.

use std::process::Command;

#[test]
fn missing_settings_exit_with_code_1_and_name_the_variable() {
    // Cargo builds the binary and gives its path to integration tests at compile time.
    let output = Command::new(env!("CARGO_BIN_EXE_notif"))
        .args(["send", "Disk", "sdb failing"])
        // Changes the child process only: the environment of the tests is untouched.
        .env_remove("TELEGRAM_BOT_TOKEN")
        .env_remove("TELEGRAM_CHAT_ID")
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty()); // errors go to stderr only
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(
        stderr.trim_end(),
        "error: environment variable `TELEGRAM_BOT_TOKEN` is missing or empty"
    );
}
