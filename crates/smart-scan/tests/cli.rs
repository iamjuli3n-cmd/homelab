//! Runs the real `smart-scan` program. Nothing is ever sent to Telegram.

use std::process::{Command, Output};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Linux refuses to run a script while any process still has it open for writing, and a program
/// started by another test can inherit that open file. So: one test at a time writes or starts.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn lock() -> MutexGuard<'static, ()> {
    // A failed test poisons the mutex; the other tests can still use it.
    ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `smart-scan <subcommand>`, without the Telegram variables of the machine running the tests.
fn smart_scan(subcommand: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_smart-scan"));
    command
        .arg(subcommand)
        .env_remove("TELEGRAM_BOT_TOKEN")
        .env_remove("TELEGRAM_CHAT_ID");
    command
}

fn run(command: &mut Command) -> Output {
    let _guard = lock();
    command.output().unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn missing_smartctl_is_an_error() {
    let output =
        run(smart_scan("check").args(["--dry-run", "--smartctl", "definitely-not-a-program"]));
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("could not run smartctl"));
}

// The fake smartctl is a shell script: these tests run on Linux, so in CI.
#[cfg(unix)]
mod with_fake_smartctl {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    use serde_json::{Value, json};
    use tempfile::TempDir;

    use super::*;

    const HEALTHY: &str = include_str!("fixtures/healthy.json");

    /// Prints scan.json, or the file named after the device: /dev/sda gives sda.json.
    const SCRIPT: &str = r#"#!/bin/sh
dir=$(dirname "$0")
case "$2" in
  --scan) cat "$dir/scan.json" ;;
  -a) cat "$dir/$(basename "$3").json" ;;
esac
"#;

    /// A directory with a fake smartctl and the disks it knows.
    struct Machine {
        dir: TempDir,
    }

    impl Machine {
        fn new(disks: &[(&str, String)]) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let devices: Vec<Value> = disks
                .iter()
                .map(|(name, _)| json!({ "name": format!("/dev/{name}") }))
                .collect();
            let scan = json!({ "smartctl": { "exit_status": 0 }, "devices": devices });

            let _guard = lock();
            fs::write(dir.path().join("scan.json"), scan.to_string()).unwrap();
            for (name, json) in disks {
                fs::write(dir.path().join(format!("{name}.json")), json).unwrap();
            }
            let script = dir.path().join("smartctl");
            fs::write(&script, SCRIPT).unwrap();
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
            Self { dir }
        }

        fn state(&self) -> PathBuf {
            self.dir.path().join("state.json")
        }

        fn command(&self, subcommand: &str) -> Command {
            let mut command = smart_scan(subcommand);
            command.arg("--state").arg(self.state());
            command
                .arg("--smartctl")
                .arg(self.dir.path().join("smartctl"));
            command
        }
    }

    fn stdout(output: &Output) -> String {
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    #[test]
    fn healthy_disk_gives_no_alert() {
        let machine = Machine::new(&[("sda", HEALTHY.to_owned())]);
        let output = run(machine.command("check").arg("--dry-run"));
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        assert_eq!(stdout(&output), "no alert\n");
        assert!(!machine.state().exists());
    }

    #[test]
    fn damaged_disk_gives_a_critical_alert() {
        let mut disk: Value = serde_json::from_str(HEALTHY).unwrap();
        let table = disk["ata_smart_attributes"]["table"]
            .as_array_mut()
            .unwrap();
        let reallocated = table.iter_mut().find(|a| a["id"] == 5).unwrap();
        reallocated["raw"]["value"] = json!(8);

        let machine = Machine::new(&[("sda", disk.to_string())]);
        let output = run(machine.command("check").arg("--dry-run"));
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        assert!(stdout(&output).contains("[critical] Secteurs défectueux en hausse"));
        assert!(stdout(&output).contains("0 -> 8"));
    }

    #[test]
    fn unreadable_disk_does_not_stop_the_others() {
        let denied = json!({ "smartctl": {
            "exit_status": 2,
            "messages": [{ "string": "Permission denied" }]
        } });
        let machine = Machine::new(&[("sda", denied.to_string()), ("sdb", HEALTHY.to_owned())]);
        let output = run(machine.command("check").arg("--dry-run"));
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        assert!(stdout(&output).contains("[info] Disque non surveillé"));
        assert!(stderr(&output).contains("/dev/sda: smartctl failed: Permission denied"));
    }

    #[test]
    fn invalid_state_file_is_an_error_and_is_kept() {
        let machine = Machine::new(&[("sda", HEALTHY.to_owned())]);
        fs::write(machine.state(), "not json").unwrap();
        let output = run(machine.command("check").arg("--dry-run"));
        assert_eq!(output.status.code(), Some(1));
        assert!(stderr(&output).contains("invalid state file"));
        assert_eq!(fs::read_to_string(machine.state()).unwrap(), "not json");
    }

    #[test]
    fn missing_token_is_an_error_even_without_alert() {
        let machine = Machine::new(&[("sda", HEALTHY.to_owned())]);
        let output = run(&mut machine.command("check"));
        assert_eq!(output.status.code(), Some(1));
        assert!(stderr(&output).contains("TELEGRAM_BOT_TOKEN"));
        assert!(!machine.state().exists());
    }

    #[test]
    fn state_is_saved_when_there_is_nothing_to_send() {
        let machine = Machine::new(&[("sda", HEALTHY.to_owned())]);
        // Fake settings are safe here: a healthy disk sends no message.
        let output = run(machine
            .command("check")
            .env("TELEGRAM_BOT_TOKEN", "fake")
            .env("TELEGRAM_CHAT_ID", "0"));
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let state = fs::read_to_string(machine.state()).unwrap();
        assert!(state.contains("TESTSERIAL1"));
    }

    #[test]
    fn recap_lists_the_disk_and_keeps_the_state() {
        let machine = Machine::new(&[("sda", HEALTHY.to_owned())]);
        let output = run(machine.command("recap").arg("--dry-run"));
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        assert_eq!(
            stdout(&output),
            "[info] Bilan hebdomadaire des disques: \
             ST1000DM003-1SB102 (TESTSERIAL1) : ok, 33 °C, secteurs défectueux : 0\n"
        );
        assert!(!machine.state().exists());
    }

    #[test]
    fn recap_needs_the_telegram_settings() {
        let machine = Machine::new(&[("sda", HEALTHY.to_owned())]);
        let output = run(&mut machine.command("recap"));
        assert_eq!(output.status.code(), Some(1));
        assert!(stderr(&output).contains("TELEGRAM_BOT_TOKEN"));
    }
}
