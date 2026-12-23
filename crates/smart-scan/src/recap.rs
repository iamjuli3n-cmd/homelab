use std::collections::BTreeSet;

use notif::{Notification, Priority};

use crate::state::State;
use crate::{Counters, DiskReport, Reading};

/// Builds the weekly summary of every disk. Silent when all is well.
pub fn recap(state: &State, readings: &[Reading]) -> Notification {
    let reports: Vec<&DiskReport> = readings.iter().filter_map(|r| r.report.as_ref()).collect();
    let seen: BTreeSet<&str> = reports.iter().map(|r| r.serial.as_str()).collect();

    let mut lines: Vec<String> = reports.iter().map(|r| disk_line(r)).collect();
    // No disk read at all is a problem too: nothing is monitored.
    let mut problem = reports.is_empty()
        || reports
            .iter()
            .any(|r| r.passed == Some(false) || bad_sectors(&r.counters) > 0);

    for (serial, disk) in &state.disks {
        if !seen.contains(serial.as_str()) {
            problem = true;
            lines.push(format!("{} ({serial}) : DISPARU", disk.model));
        }
    }

    for reading in readings.iter().filter(|r| r.report.is_none()) {
        lines.push(format!("{} : non surveillé", reading.device));
    }

    if lines.is_empty() {
        lines.push("aucun disque détecté".to_owned());
    }

    let priority = if problem {
        Priority::Warning
    } else {
        Priority::Info
    };
    Notification::new("Bilan hebdomadaire des disques", lines.join("\n")).with_priority(priority)
}

/// E.g. `ST1000 (S1) : ok, 32 °C, secteurs défectueux : 0`.
fn disk_line(report: &DiskReport) -> String {
    let status = match report.passed {
        Some(true) => "ok",
        Some(false) => "EN PANNE",
        None => "état inconnu",
    };
    // An unknown temperature gives an empty text, so it simply disappears from the line.
    let temperature = report
        .temperature
        .map(|t| format!("{t} °C, "))
        .unwrap_or_default();
    format!(
        "{} ({}) : {status}, {temperature}secteurs défectueux : {}",
        report.model,
        report.serial,
        bad_sectors(&report.counters)
    )
}

fn bad_sectors(counters: &Counters) -> u64 {
    [
        counters.reallocated,
        counters.pending,
        counters.uncorrectable,
    ]
    .into_iter()
    .flatten() // skips the None values
    .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DiskState;

    fn healthy() -> DiskReport {
        DiskReport {
            serial: "S1".to_owned(),
            model: "ST1000".to_owned(),
            passed: Some(true),
            temperature: Some(32),
            counters: Counters {
                reallocated: Some(0),
                pending: Some(0),
                uncorrectable: Some(0),
                crc_errors: Some(0),
            },
        }
    }

    fn on(device: &str, report: Option<DiskReport>) -> Reading {
        Reading {
            device: device.to_owned(),
            report,
        }
    }

    /// State that knows the disk S1.
    fn known_disk() -> State {
        let disk = DiskState {
            model: "ST1000".to_owned(),
            ..DiskState::default()
        };
        let mut state = State::default();
        state.disks.insert("S1".to_owned(), disk);
        state
    }

    /// Priority and message of the recap of a single known disk.
    fn recap_of(report: DiskReport) -> (Priority, String) {
        let recap = recap(&known_disk(), &[on("/dev/sda", Some(report))]);
        (recap.priority, recap.message)
    }

    #[test]
    fn healthy_disk_is_silent() {
        let recap = recap(&known_disk(), &[on("/dev/sda", Some(healthy()))]);
        assert_eq!(recap.title, "Bilan hebdomadaire des disques");
        assert_eq!(recap.priority, Priority::Info);
        assert_eq!(
            recap.message,
            "ST1000 (S1) : ok, 32 °C, secteurs défectueux : 0"
        );
    }

    #[test]
    fn unknown_temperature_is_left_out() {
        let (_, message) = recap_of(DiskReport {
            temperature: None,
            ..healthy()
        });
        assert_eq!(message, "ST1000 (S1) : ok, secteurs défectueux : 0");
    }

    #[test]
    fn failing_disk_is_a_warning() {
        let (priority, message) = recap_of(DiskReport {
            passed: Some(false),
            ..healthy()
        });
        assert_eq!(priority, Priority::Warning);
        assert!(message.contains("EN PANNE"));
    }

    #[test]
    fn unknown_health_stays_silent() {
        let (priority, message) = recap_of(DiskReport {
            passed: None,
            ..healthy()
        });
        assert_eq!(priority, Priority::Info);
        assert!(message.contains("état inconnu"));
    }

    #[test]
    fn bad_sectors_are_added_up() {
        let (priority, message) = recap_of(DiskReport {
            counters: Counters {
                reallocated: Some(2),
                pending: Some(1),
                uncorrectable: None,
                crc_errors: Some(9), // not a sector: must not be counted
            },
            ..healthy()
        });
        assert_eq!(priority, Priority::Warning);
        assert!(message.ends_with("secteurs défectueux : 3"));
    }

    #[test]
    fn missing_disk_is_a_warning() {
        let other = DiskReport {
            serial: "S2".to_owned(),
            ..healthy()
        };
        let recap = recap(&known_disk(), &[on("/dev/sda", Some(other))]);
        assert_eq!(recap.priority, Priority::Warning);
        assert!(recap.message.ends_with("\nST1000 (S1) : DISPARU"));
    }

    #[test]
    fn unreadable_device_is_listed_silently() {
        let recap = recap(
            &known_disk(),
            &[on("/dev/sda", Some(healthy())), on("/dev/sdb", None)],
        );
        assert_eq!(recap.priority, Priority::Info);
        assert!(recap.message.ends_with("\n/dev/sdb : non surveillé"));
    }

    #[test]
    fn no_disk_at_all_is_a_warning() {
        let recap = recap(&State::default(), &[]);
        assert_eq!(recap.priority, Priority::Warning);
        assert_eq!(recap.message, "aucun disque détecté");
    }
}
