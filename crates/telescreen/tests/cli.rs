//! Runs the real `telescreen` program, always on a fake root: it can never stop the machine.

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Output, Stdio};

use tempfile::TempDir;

fn telescreen(root: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_telescreen"));
    command.arg("--root").arg(root);
    command
}

fn write(root: &TempDir, path: &str, content: &str) {
    let path = root.path().join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// A processor at 41 °C, a disk at `disk` °C and 25 % of memory used.
fn machine(disk: u32) -> TempDir {
    let root = tempfile::tempdir().unwrap();
    write(&root, "sys/class/hwmon/hwmon0/name", "coretemp\n");
    write(&root, "sys/class/hwmon/hwmon0/temp1_input", "41000\n");
    write(&root, "sys/class/hwmon/hwmon1/name", "drivetemp\n");
    write(&root, "sys/class/hwmon/hwmon1/device/model", "ST1000\n");
    let value = format!("{disk}000\n");
    write(&root, "sys/class/hwmon/hwmon1/temp1_input", &value);
    let memory = "MemTotal: 1000 kB\nMemFree: 100 kB\nMemAvailable: 750 kB\n";
    write(&root, "proc/meminfo", memory);
    root
}

#[test]
fn status_prints_every_value() {
    let root = machine(33);
    let output = telescreen(root.path()).arg("--status").output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        stdout(&output),
        "Processeur : 41 °C\nDisque ST1000 : 33 °C\nMémoire : 25 %\n"
    );
}

#[test]
fn status_without_any_sensor_fails() {
    let root = tempfile::tempdir().unwrap();
    let output = telescreen(root.path()).arg("--status").output().unwrap();
    assert_eq!(output.status.code(), Some(1));
}

#[test]
fn help_and_version_are_available() {
    let root = tempfile::tempdir().unwrap();
    let help = telescreen(root.path()).arg("--help").output().unwrap();
    assert_eq!(help.status.code(), Some(0));
    assert!(stdout(&help).contains("--allow-shutdown"));
    let version = telescreen(root.path()).arg("--version").output().unwrap();
    assert_eq!(version.status.code(), Some(0));
    assert!(stdout(&version).starts_with("telescreen "));
}

#[test]
fn unknown_option_exits_with_2() {
    let root = tempfile::tempdir().unwrap();
    let output = telescreen(root.path()).arg("--unknown").output().unwrap();
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn dry_run_prints_the_alert_and_keeps_running() {
    let root = machine(56);
    let mut child = telescreen(root.path())
        .arg("--dry-run")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let still_running = child.try_wait().unwrap().is_none();
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(
        line,
        "[warning] Disque ST1000 : trop chaud | Température : 56 °C\n"
    );
    assert!(still_running);
}
