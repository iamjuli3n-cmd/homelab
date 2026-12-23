use std::path::PathBuf;
use std::process::Command;

use serde::Deserialize;

use crate::{DiskReport, Error, parse_report};

/// Runs the `smartctl` program.
#[derive(Debug, Clone)]
pub struct Smartctl {
    program: PathBuf,
}

impl Smartctl {
    /// `program` is a name looked up in `PATH`, or a full path.
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
        }
    }

    /// Lists the device names, e.g. `/dev/sda`.
    pub fn scan(&self) -> Result<Vec<String>, Error> {
        let json = self.run(&["--json", "--scan"])?;
        check_messages(&json)?;
        parse_scan(&json)
    }

    /// Reads the SMART data of one device.
    // No `-d <type>`: --scan lists SATA disks as "scsi", and forcing that type
    // would disable the automatic SATA detection.
    pub fn read(&self, device: &str) -> Result<DiskReport, Error> {
        let json = self.run(&["--json", "-a", device])?;
        check_messages(&json)?;
        parse_report(&json)
    }

    /// Returns what smartctl printed on its standard output.
    fn run(&self, args: &[&str]) -> Result<String, Error> {
        // No shell involved: arguments are passed as is, so nothing can be injected.
        let output = Command::new(&self.program)
            .args(args)
            .output()
            .map_err(Error::Launch)?;
        // output.status is ignored on purpose: a failing disk also gives a non-zero exit code.
        // check_messages finds the real errors in the JSON.
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

#[derive(Deserialize)]
struct RawScan {
    #[serde(default)] // key absent: no disk, so an empty list
    devices: Vec<RawDevice>,
}

#[derive(Deserialize)]
struct RawDevice {
    name: String,
}

fn parse_scan(json: &str) -> Result<Vec<String>, Error> {
    let raw: RawScan = serde_json::from_str(json).map_err(Error::Json)?;
    Ok(raw.devices.into_iter().map(|d| d.name).collect())
}

#[derive(Deserialize)]
struct RawOutput {
    smartctl: RawSmartctl,
}

#[derive(Deserialize)]
struct RawSmartctl {
    exit_status: u8,
    #[serde(default)]
    messages: Vec<RawMessage>,
}

#[derive(Deserialize)]
struct RawMessage {
    string: String,
}

/// Bit 0: invalid command line. Bit 1: the device could not be opened.
/// Bits 3 to 7 describe the health of the disk: they are not errors of the command.
const COMMAND_FAILED: u8 = 0b11;

/// Fails when smartctl reports that the command itself did not work.
fn check_messages(json: &str) -> Result<(), Error> {
    let raw: RawOutput = serde_json::from_str(json).map_err(Error::Json)?;
    // Bitwise AND keeps only the two bits we care about.
    if raw.smartctl.exit_status & COMMAND_FAILED == 0 {
        return Ok(());
    }

    let messages: Vec<String> = raw
        .smartctl
        .messages
        .into_iter()
        .map(|m| m.string)
        .collect();
    Err(Error::Smartctl(if messages.is_empty() {
        "unknown error".to_owned()
    } else {
        messages.join("; ")
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimal smartctl output with an exit status and no message.
    fn output_with_status(status: u8) -> String {
        format!(r#"{{ "smartctl": {{ "exit_status": {status} }} }}"#)
    }

    #[test]
    fn scan_lists_devices_in_order() {
        let json = r#"{ "devices": [
            { "name": "/dev/sda", "type": "scsi" },
            { "name": "/dev/sdb", "type": "scsi" }
        ] }"#;
        assert_eq!(parse_scan(json).unwrap(), ["/dev/sda", "/dev/sdb"]);
    }

    #[test]
    fn scan_accepts_an_empty_list() {
        assert!(parse_scan(r#"{ "devices": [] }"#).unwrap().is_empty());
    }

    #[test]
    fn scan_without_devices_key_is_empty() {
        assert!(parse_scan("{}").unwrap().is_empty());
    }

    #[test]
    fn status_zero_is_ok() {
        assert!(check_messages(&output_with_status(0)).is_ok());
    }

    #[test]
    fn open_failure_keeps_the_message() {
        // Real output of smartctl 7.4 when it is not run as root.
        let json = r#"{ "smartctl": {
            "messages": [{
                "string": "Smartctl open device: /dev/sda failed: Permission denied",
                "severity": "error"
            }],
            "exit_status": 2
        } }"#;
        assert_eq!(
            check_messages(json).unwrap_err().to_string(),
            "smartctl failed: Smartctl open device: /dev/sda failed: Permission denied"
        );
    }

    #[test]
    fn several_messages_are_joined() {
        let json = r#"{ "smartctl": {
            "messages": [{ "string": "first" }, { "string": "second" }],
            "exit_status": 1
        } }"#;
        assert_eq!(
            check_messages(json).unwrap_err().to_string(),
            "smartctl failed: first; second"
        );
    }

    #[test]
    fn failure_without_message_is_unknown() {
        let err = check_messages(&output_with_status(1)).unwrap_err();
        assert_eq!(err.to_string(), "smartctl failed: unknown error");
    }

    #[test]
    fn disk_health_bits_are_not_errors() {
        // 8: the disk is failing. 64: it has logged errors. The JSON is still valid.
        for status in [8, 64] {
            assert!(check_messages(&output_with_status(status)).is_ok());
        }
    }

    #[test]
    fn command_error_wins_over_health_bits() {
        assert!(check_messages(&output_with_status(0b1010)).is_err());
    }

    #[test]
    fn empty_output_is_invalid_json() {
        assert!(matches!(check_messages(""), Err(Error::Json(_))));
    }

    #[test]
    fn missing_program_is_a_launch_error() {
        let smartctl = Smartctl::new("definitely-not-a-program");
        assert!(matches!(smartctl.scan(), Err(Error::Launch(_))));
        assert!(matches!(smartctl.read("/dev/sda"), Err(Error::Launch(_))));
    }
}
