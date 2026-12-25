use std::time::Duration;

/// Failed readings in a row before a sensor is considered lost.
const MAX_FAILURES: u32 = 5;

/// When a value deserves an alert.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Alert above this value...
    pub alert_above: i32,
    /// ...when it lasts this long.
    pub alert_after: Duration,
    /// Back to normal at this value or less.
    // Lower than alert_above: a value going back and forth around the limit sends one alert.
    pub clear_at: i32,
    /// Critical from this value, included. `None`: never critical.
    pub critical_from: Option<i32>,
    /// How long the critical value must last.
    pub critical_after: Duration,
    /// From this value, measure more often. `None`: never.
    pub near_from: Option<i32>,
}

/// Processor temperature in °C. The processor also protects itself around 100 °C.
pub const CPU: Limits = Limits {
    alert_above: 85,
    alert_after: Duration::from_secs(60),
    clear_at: 75,
    critical_from: Some(95),
    critical_after: Duration::from_secs(60),
    near_from: Some(70),
};

/// Disk temperature in °C. A disk heats up slowly, so the alert does not need to wait.
pub const DISK: Limits = Limits {
    alert_above: 55,
    alert_after: Duration::ZERO,
    clear_at: 50,
    critical_from: Some(60),
    critical_after: Duration::from_secs(300),
    near_from: Some(50),
};

/// Memory used in %. A full memory damages nothing: never critical.
pub const MEMORY: Limits = Limits {
    alert_above: 90,
    alert_after: Duration::from_secs(300),
    clear_at: 85,
    critical_from: None,
    critical_after: Duration::ZERO,
    near_from: None,
};

/// Something worth telling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// The value has been too high for too long.
    Alert,
    /// The value is low again after an alert.
    BackToNormal,
    /// The value is dangerous for the hardware.
    Critical,
    /// The sensor no longer answers.
    SensorLost,
}

/// Follows one value over time.
#[derive(Debug)]
pub struct Watch {
    limits: Limits,
    /// When the value went over the alert limit. `None`: it is not over it.
    above_since: Option<Duration>,
    /// Same for the critical limit.
    critical_since: Option<Duration>,
    /// An alert was sent and the value is not back to normal yet.
    alerted: bool,
    /// The critical event was already given.
    critical_reported: bool,
    critical: bool,
    near: bool,
    failures: u32,
}

impl Watch {
    /// Starts with a normal value.
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            above_since: None,
            critical_since: None,
            alerted: false,
            critical_reported: false,
            critical: false,
            near: false,
            failures: 0,
        }
    }

    /// Takes a new reading into account. `value`: `None` when the reading failed.
    /// `now`: time since the program started.
    pub fn update(&mut self, value: Option<i32>, now: Duration) -> Option<Event> {
        let Some(value) = value else {
            return self.reading_failed();
        };
        let limits = self.limits; // Copy: a plain copy, so `self` stays free to be modified
        self.failures = 0;
        self.near = limits.near_from.is_some_and(|limit| value >= limit);

        let is_above = value > limits.alert_above;
        let above_for_long = lasts(&mut self.above_since, is_above, limits.alert_after, now);

        let is_hot = limits.critical_from.is_some_and(|limit| value >= limit);
        self.critical = lasts(&mut self.critical_since, is_hot, limits.critical_after, now);
        if !is_hot {
            self.critical_reported = false;
        }

        // Critical first: it wins over a simple alert, and counts as one.
        if self.critical && !self.critical_reported {
            self.critical_reported = true;
            self.alerted = true;
            return Some(Event::Critical);
        }
        if above_for_long && !self.alerted {
            self.alerted = true;
            return Some(Event::Alert);
        }
        if self.alerted && value <= limits.clear_at {
            self.alerted = false;
            return Some(Event::BackToNormal);
        }
        None
    }

    /// The critical condition still holds.
    pub fn is_critical(&self) -> bool {
        self.critical
    }

    /// The value is close to a limit: it should be measured more often.
    pub fn is_near(&self) -> bool {
        self.near
    }

    fn reading_failed(&mut self) -> Option<Event> {
        // Durations restart from zero: never shut down without fresh proof.
        self.above_since = None;
        self.critical_since = None;
        self.critical = false;

        // saturating_add stops at the maximum instead of overflowing.
        self.failures = self.failures.saturating_add(1);
        // `==` and not `>=`: the event is given once, on the fifth failure.
        (self.failures == MAX_FAILURES).then_some(Event::SensorLost)
    }
}

/// True when the condition has been holding for at least `duration`.
/// `since` remembers when it started.
fn lasts(since: &mut Option<Duration>, condition: bool, duration: Duration, now: Duration) -> bool {
    if !condition {
        *since = None;
        return false;
    }
    // Keeps the first time, or stores `now` when the condition has just started.
    let start = *since.get_or_insert(now);
    now.saturating_sub(start) >= duration
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feeds readings (seconds, value) and returns the events with their time.
    fn feed(watch: &mut Watch, readings: &[(u64, Option<i32>)]) -> Vec<(u64, Event)> {
        readings
            .iter()
            .filter_map(|&(seconds, value)| {
                let event = watch.update(value, Duration::from_secs(seconds))?;
                Some((seconds, event))
            })
            .collect()
    }

    /// Same, for readings that all succeed, on a new watch.
    fn play(limits: Limits, readings: &[(u64, i32)]) -> Vec<(u64, Event)> {
        let readings: Vec<_> = readings.iter().map(|&(t, v)| (t, Some(v))).collect();
        feed(&mut Watch::new(limits), &readings)
    }

    /// The same value every 10 seconds, both ends included.
    fn steady(from: u64, to: u64, value: i32) -> Vec<(u64, i32)> {
        (from..=to).step_by(10).map(|t| (t, value)).collect()
    }

    #[test]
    fn value_at_the_limit_is_accepted() {
        assert_eq!(play(CPU, &steady(0, 600, 85)), []);
    }

    #[test]
    fn alert_waits_for_the_duration_and_is_given_once() {
        let events = play(CPU, &[(0, 86), (50, 86), (60, 86), (70, 86)]);
        assert_eq!(events, [(60, Event::Alert)]);
    }

    #[test]
    fn short_drop_restarts_the_duration() {
        let events = play(CPU, &[(0, 86), (50, 80), (60, 86), (110, 86)]);
        assert_eq!(events, []);
    }

    #[test]
    fn back_to_normal_waits_for_the_clear_limit() {
        let events = play(CPU, &[(0, 86), (60, 86), (70, 80), (80, 75), (90, 75)]);
        assert_eq!(events, [(60, Event::Alert), (80, Event::BackToNormal)]);
    }

    #[test]
    fn new_alert_is_possible_after_back_to_normal() {
        let events = play(CPU, &[(0, 86), (60, 86), (70, 75), (80, 86), (140, 86)]);
        assert_eq!(
            events,
            [
                (60, Event::Alert),
                (70, Event::BackToNormal),
                (140, Event::Alert)
            ]
        );
    }

    #[test]
    fn disk_alert_is_immediate() {
        assert_eq!(play(DISK, &[(0, 55)]), []);
        assert_eq!(play(DISK, &[(0, 56)]), [(0, Event::Alert)]);
    }

    #[test]
    fn disk_becomes_critical_after_five_minutes() {
        let events = play(DISK, &steady(0, 900, 60));
        assert_eq!(events, [(0, Event::Alert), (300, Event::Critical)]);
    }

    #[test]
    fn short_drop_restarts_the_critical_duration() {
        let mut readings = steady(0, 290, 60);
        readings.push((300, 59));
        readings.extend(steady(310, 600, 60));
        assert_eq!(play(DISK, &readings), [(0, Event::Alert)]);
        readings.push((610, 60));
        assert_eq!(
            play(DISK, &readings),
            [(0, Event::Alert), (610, Event::Critical)]
        );
    }

    #[test]
    fn critical_replaces_the_alert() {
        assert_eq!(play(CPU, &steady(0, 120, 96)), [(60, Event::Critical)]);
    }

    #[test]
    fn critical_ends_below_its_limit_and_normal_comes_later() {
        let mut watch = Watch::new(DISK);
        let hot: Vec<_> = steady(0, 300, 60)
            .into_iter()
            .map(|(t, v)| (t, Some(v)))
            .collect();
        feed(&mut watch, &hot);
        assert!(watch.is_critical());

        assert_eq!(feed(&mut watch, &[(310, Some(58))]), []);
        assert!(!watch.is_critical());

        let events = feed(&mut watch, &[(320, Some(50))]);
        assert_eq!(events, [(320, Event::BackToNormal)]);
    }

    #[test]
    fn critical_can_happen_again() {
        let mut readings = steady(0, 300, 60);
        readings.push((310, 59));
        readings.extend(steady(320, 620, 60));
        assert_eq!(
            play(DISK, &readings),
            [
                (0, Event::Alert),
                (300, Event::Critical),
                (620, Event::Critical)
            ]
        );
    }

    #[test]
    fn failed_reading_restarts_the_critical_duration() {
        let mut watch = Watch::new(DISK);
        let mut readings: Vec<_> = steady(0, 290, 60)
            .into_iter()
            .map(|(t, v)| (t, Some(v)))
            .collect();
        readings.extend([(295, None), (300, Some(60)), (590, Some(60))]);
        assert_eq!(feed(&mut watch, &readings), [(0, Event::Alert)]);
        assert!(!watch.is_critical());
    }

    #[test]
    fn failed_reading_restarts_the_alert_duration() {
        let mut watch = Watch::new(CPU);
        let readings = [(0, Some(86)), (50, None), (60, Some(86)), (110, Some(86))];
        assert_eq!(feed(&mut watch, &readings), []);
    }

    #[test]
    fn failed_reading_cancels_the_critical_state() {
        let mut watch = Watch::new(CPU);
        feed(&mut watch, &[(0, Some(96)), (60, Some(96))]);
        assert!(watch.is_critical());
        feed(&mut watch, &[(70, None)]);
        assert!(!watch.is_critical());
    }

    #[test]
    fn full_memory_is_never_critical() {
        assert_eq!(play(MEMORY, &steady(0, 3600, 100)), [(300, Event::Alert)]);
    }

    #[test]
    fn success_resets_the_failures() {
        let mut watch = Watch::new(CPU);
        let mut readings = vec![(0, None); 4];
        readings.push((0, Some(40)));
        readings.extend([(0, None); 4]);
        assert_eq!(feed(&mut watch, &readings), []);
    }

    #[test]
    fn lost_sensor_is_reported_once() {
        let mut watch = Watch::new(CPU);
        let readings: Vec<_> = (1..=10).map(|t| (t, None)).collect();
        assert_eq!(feed(&mut watch, &readings), [(5, Event::SensorLost)]);
    }

    #[test]
    fn near_depends_on_the_sensor() {
        let near = |limits, value| {
            let mut watch = Watch::new(limits);
            watch.update(Some(value), Duration::ZERO);
            watch.is_near()
        };
        assert!(!near(CPU, 69));
        assert!(near(CPU, 70));
        assert!(!near(DISK, 49));
        assert!(near(DISK, 50));
        assert!(!near(MEMORY, 100));
    }

    #[test]
    fn failed_reading_keeps_the_near_state() {
        let mut watch = Watch::new(CPU);
        feed(&mut watch, &[(0, Some(70)), (10, None)]);
        assert!(watch.is_near());
    }
}
