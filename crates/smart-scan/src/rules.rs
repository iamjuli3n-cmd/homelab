use std::collections::BTreeSet;

use notif::{Notification, Priority};

use crate::state::{DiskState, State};
use crate::{Counters, DiskReport};

/// Above this temperature in °C, a disk is too hot.
pub const HOT_ABOVE: i64 = 55;
/// A hot disk is considered cool again at this temperature in °C.
// Lower than HOT_ABOVE: a disk going back and forth around 55 °C sends one alert, not ten.
pub const COOL_AT: i64 = 50;

/// Result of reading one device. `None`: it could not be read (the caller logs the reason).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    /// Device name, e.g. `/dev/sda`.
    pub device: String,
    /// What the disk said, if it could be read.
    pub report: Option<DiskReport>,
}

/// Compares the readings with the previous state.
/// Returns the new state and the alerts to send. `old` is not modified.
// The caller saves the new state only once the alerts are sent, so none can be lost.
pub fn evaluate(old: &State, readings: &[Reading]) -> (State, Vec<Notification>) {
    let mut new = State {
        disks: old.disks.clone(),
        unreadable: BTreeSet::new(),
    };
    let mut alerts = Vec::new();
    let mut seen = BTreeSet::new();
    let mut not_monitored = Vec::new();

    for reading in readings {
        // let ... else: unwraps the report, or runs the block and moves on.
        let Some(report) = &reading.report else {
            new.unreadable.insert(reading.device.clone());
            if !old.unreadable.contains(&reading.device) {
                not_monitored.push(alert(
                    Priority::Info,
                    "Disque non surveillé",
                    format!(
                        "{} : données SMART illisibles, détail dans le journal",
                        reading.device
                    ),
                ));
            }
            continue;
        };
        seen.insert(report.serial.as_str());
        // entry: the known disk, or an empty DiskState inserted for a new one.
        let disk = new.disks.entry(report.serial.clone()).or_default();
        update_disk(disk, report, &mut alerts);
    }

    for (serial, disk) in &mut new.disks {
        if !seen.contains(serial.as_str()) && !disk.missing {
            disk.missing = true;
            alerts.push(alert(
                Priority::Warning,
                "Disque disparu",
                format!("{} ({serial}) n'est plus détecté", disk.model),
            ));
        }
    }

    alerts.extend(not_monitored);
    (new, alerts)
}

/// Applies the rules of a disk that was read, then stores its new values.
fn update_disk(disk: &mut DiskState, report: &DiskReport, alerts: &mut Vec<Notification>) {
    let name = format!("{} ({})", report.model, report.serial);

    if disk.missing {
        alerts.push(alert(
            Priority::Info,
            "Disque de retour",
            format!("{name} est de nouveau détecté"),
        ));
    }

    if report.passed == Some(false) && !disk.failing {
        alerts.push(alert(
            Priority::Critical,
            "Disque en panne",
            format!("{name} signale une panne : copier ses données maintenant"),
        ));
    }

    let increases = sector_increases(&disk.counters, &report.counters);
    if !increases.is_empty() {
        alerts.push(alert(
            Priority::Critical,
            "Secteurs défectueux en hausse",
            format!("{name} : {}", increases.join(", ")),
        ));
    }

    // Both values are needed: without a previous one, the counter may come from an old cable.
    if let (Some(before), Some(now)) = (disk.counters.crc_errors, report.counters.crc_errors)
        && now > before
    {
        alerts.push(alert(
            Priority::Warning,
            "Erreurs de câble",
            format!("{name} : erreurs CRC {before} -> {now}, vérifier le câble"),
        ));
    }

    if let Some(temperature) = report.temperature {
        if temperature > HOT_ABOVE {
            if !disk.hot {
                alerts.push(alert(
                    Priority::Warning,
                    "Disque trop chaud",
                    format!("{name} est à {temperature} °C"),
                ));
            }
            disk.hot = true;
        } else if temperature <= COOL_AT {
            disk.hot = false;
        }
        // In between: unchanged.
    }

    disk.model = report.model.clone();
    disk.missing = false;
    if let Some(passed) = report.passed {
        disk.failing = !passed;
    }
    disk.counters = merge(&disk.counters, &report.counters);
}

/// One text per sector counter that went up, e.g. `en attente 0 -> 3`.
fn sector_increases(before: &Counters, now: &Counters) -> Vec<String> {
    [
        ("réalloués", before.reallocated, now.reallocated),
        ("en attente", before.pending, now.pending),
        ("irrécupérables", before.uncorrectable, now.uncorrectable),
    ]
    .into_iter()
    .filter_map(|(label, before, now)| {
        // No previous value counts as 0: a new disk that is already damaged is reported.
        let before = before.unwrap_or(0);
        let now = now?; // inside this closure, `?` returns None: nothing to report
        (now > before).then(|| format!("{label} {before} -> {now}"))
    })
    .collect()
}

/// The new counters, keeping the previous value of those the disk did not report this time.
fn merge(before: &Counters, now: &Counters) -> Counters {
    Counters {
        reallocated: now.reallocated.or(before.reallocated),
        pending: now.pending.or(before.pending),
        uncorrectable: now.uncorrectable.or(before.uncorrectable),
        crc_errors: now.crc_errors.or(before.crc_errors),
    }
}

fn alert(priority: Priority, title: &str, message: String) -> Notification {
    Notification::new(title, message).with_priority(priority)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn healthy() -> DiskReport {
        DiskReport {
            serial: "S1".to_owned(),
            model: "ST1000".to_owned(),
            passed: Some(true),
            temperature: Some(32),
            counters: counters(0, 0, 0, 0),
        }
    }

    fn counters(reallocated: u64, pending: u64, uncorrectable: u64, crc_errors: u64) -> Counters {
        Counters {
            reallocated: Some(reallocated),
            pending: Some(pending),
            uncorrectable: Some(uncorrectable),
            crc_errors: Some(crc_errors),
        }
    }

    fn with_counters(counters: Counters) -> DiskReport {
        DiskReport {
            counters,
            ..healthy() // every other field comes from healthy()
        }
    }

    fn at(temperature: i64) -> DiskReport {
        DiskReport {
            temperature: Some(temperature),
            ..healthy()
        }
    }

    fn on(device: &str, report: DiskReport) -> Reading {
        Reading {
            device: device.to_owned(),
            report: Some(report),
        }
    }

    fn unreadable(device: &str) -> Reading {
        Reading {
            device: device.to_owned(),
            report: None,
        }
    }

    /// Alerts in a form that is easy to compare.
    type Texts = Vec<(Priority, String, String)>;

    /// Plays several daily runs in a row, starting from an empty state.
    fn play(days: &[Vec<Reading>]) -> (State, Vec<Texts>) {
        let mut state = State::default();
        let mut history = Vec::new();
        for readings in days {
            let (new, alerts) = evaluate(&state, readings);
            state = new;
            history.push(
                alerts
                    .into_iter()
                    .map(|n| (n.priority, n.title, n.message))
                    .collect(),
            );
        }
        (state, history)
    }

    /// Same, with a single disk on /dev/sda.
    fn play_disk(days: &[DiskReport]) -> (State, Vec<Texts>) {
        let days: Vec<_> = days
            .iter()
            .map(|r| vec![on("/dev/sda", r.clone())])
            .collect();
        play(&days)
    }

    fn text(priority: Priority, title: &str, message: &str) -> (Priority, String, String) {
        (priority, title.to_owned(), message.to_owned())
    }

    #[test]
    fn new_healthy_disk_is_stored_without_alert() {
        let (state, history) = play_disk(&[healthy()]);
        assert_eq!(history, [vec![]]);
        assert_eq!(
            state.disks["S1"],
            DiskState {
                model: "ST1000".to_owned(),
                counters: counters(0, 0, 0, 0),
                failing: false,
                hot: false,
                missing: false,
            }
        );
    }

    #[test]
    fn unchanged_disk_stays_quiet() {
        let (_, history) = play_disk(&[healthy(), healthy()]);
        assert_eq!(history, [vec![], vec![]]);
    }

    #[test]
    fn new_disk_already_damaged_is_reported() {
        let (_, history) = play_disk(&[with_counters(counters(0, 3, 0, 0))]);
        assert_eq!(
            history[0],
            [text(
                Priority::Critical,
                "Secteurs défectueux en hausse",
                "ST1000 (S1) : en attente 0 -> 3"
            )]
        );
    }

    #[test]
    fn old_cable_errors_of_a_new_disk_are_only_stored() {
        let (state, history) = play_disk(&[with_counters(counters(0, 0, 0, 12))]);
        assert_eq!(history, [vec![]]);
        assert_eq!(state.disks["S1"].counters.crc_errors, Some(12));
    }

    #[test]
    fn increased_counters_share_one_alert() {
        let (_, history) = play_disk(&[
            with_counters(counters(0, 1, 0, 0)),
            with_counters(counters(8, 2, 0, 0)),
        ]);
        assert_eq!(
            history[1],
            [text(
                Priority::Critical,
                "Secteurs défectueux en hausse",
                "ST1000 (S1) : réalloués 0 -> 8, en attente 1 -> 2"
            )]
        );
    }

    #[test]
    fn uncorrectable_sectors_are_reported() {
        let (_, history) = play_disk(&[healthy(), with_counters(counters(0, 0, 1, 0))]);
        assert_eq!(history[1][0].2, "ST1000 (S1) : irrécupérables 0 -> 1");
    }

    #[test]
    fn decrease_is_stored_and_next_increase_is_reported() {
        let (_, history) = play_disk(&[
            with_counters(counters(0, 5, 0, 0)),
            with_counters(counters(0, 2, 0, 0)),
            with_counters(counters(0, 3, 0, 0)),
        ]);
        assert_eq!(history[1], []);
        assert_eq!(history[2].len(), 1);
        assert_eq!(history[2][0].2, "ST1000 (S1) : en attente 2 -> 3");
    }

    #[test]
    fn new_cable_errors_are_a_warning() {
        let (_, history) = play_disk(&[
            with_counters(counters(0, 0, 0, 1)),
            with_counters(counters(0, 0, 0, 4)),
            with_counters(counters(0, 0, 0, 4)),
        ]);
        assert_eq!(
            history[1],
            [text(
                Priority::Warning,
                "Erreurs de câble",
                "ST1000 (S1) : erreurs CRC 1 -> 4, vérifier le câble"
            )]
        );
        assert_eq!(history[2], []);
    }

    #[test]
    fn unreported_counters_keep_their_previous_value() {
        let (state, history) = play_disk(&[
            with_counters(counters(4, 3, 2, 1)),
            with_counters(Counters::default()),
        ]);
        assert_eq!(history[1], []);
        assert_eq!(state.disks["S1"].counters, counters(4, 3, 2, 1));
    }

    #[test]
    fn failing_disk_is_reported_once() {
        let failing = DiskReport {
            passed: Some(false),
            ..healthy()
        };
        let (state, history) = play_disk(&[failing.clone(), failing]);
        assert_eq!(
            history[0],
            [text(
                Priority::Critical,
                "Disque en panne",
                "ST1000 (S1) signale une panne : copier ses données maintenant"
            )]
        );
        assert_eq!(history[1], []);
        assert!(state.disks["S1"].failing);
    }

    #[test]
    fn unknown_health_keeps_the_failing_flag() {
        let health = |passed| DiskReport {
            passed,
            ..healthy()
        };
        let (state, history) = play_disk(&[health(Some(false)), health(None)]);
        assert_eq!(history[1], []);
        assert!(state.disks["S1"].failing);
    }

    #[test]
    fn limit_temperature_is_accepted() {
        let (_, history) = play_disk(&[at(55)]);
        assert_eq!(history, [vec![]]);
    }

    #[test]
    fn temperature_around_the_limit_is_reported_once() {
        let (_, history) = play_disk(&[at(56), at(53), at(57)]);
        assert_eq!(
            history[0],
            [text(
                Priority::Warning,
                "Disque trop chaud",
                "ST1000 (S1) est à 56 °C"
            )]
        );
        assert_eq!(history[1..], [vec![], vec![]]);
    }

    #[test]
    fn disk_that_cooled_down_can_be_reported_again() {
        let (_, history) = play_disk(&[at(56), at(50), at(56)]);
        assert_eq!(history.iter().map(Vec::len).collect::<Vec<_>>(), [1, 0, 1]);
    }

    #[test]
    fn missing_disk_is_reported_once() {
        let (state, history) = play(&[vec![on("/dev/sda", healthy())], vec![], vec![]]);
        assert_eq!(
            history[1],
            [text(
                Priority::Warning,
                "Disque disparu",
                "ST1000 (S1) n'est plus détecté"
            )]
        );
        assert_eq!(history[2], []);
        assert!(state.disks["S1"].missing);
    }

    #[test]
    fn returning_disk_is_reported() {
        let day = vec![on("/dev/sda", healthy())];
        let (state, history) = play(&[day.clone(), vec![], day]);
        assert_eq!(
            history[2],
            [text(
                Priority::Info,
                "Disque de retour",
                "ST1000 (S1) est de nouveau détecté"
            )]
        );
        assert!(!state.disks["S1"].missing);
    }

    #[test]
    fn disk_is_recognised_on_another_device() {
        let (_, history) = play(&[
            vec![on("/dev/sda", healthy())],
            vec![on("/dev/sdb", healthy())],
        ]);
        assert_eq!(history[1], []);
    }

    #[test]
    fn unreadable_device_is_reported_once() {
        let (state, history) = play(&[vec![unreadable("/dev/sdb")], vec![unreadable("/dev/sdb")]]);
        assert_eq!(
            history[0],
            [text(
                Priority::Info,
                "Disque non surveillé",
                "/dev/sdb : données SMART illisibles, détail dans le journal"
            )]
        );
        assert_eq!(history[1], []);
        assert!(state.unreadable.contains("/dev/sdb"));
    }

    #[test]
    fn disk_alerts_come_before_unreadable_devices() {
        let (_, history) = play(&[vec![unreadable("/dev/sda"), on("/dev/sdb", at(60))]]);
        let titles: Vec<_> = history[0].iter().map(|a| a.1.as_str()).collect();
        assert_eq!(titles, ["Disque trop chaud", "Disque non surveillé"]);
    }
}
