use std::io;
use std::path::Path;
use std::time::Duration;

use crate::{
    CPU, DISK, Event, Limits, MEMORY, Message, Priority, Sensor, Watch, find_cpu, find_disks,
    find_memory,
};

/// Time between two measurements when everything is fine.
const QUIET: Duration = Duration::from_secs(60);
/// Time between two measurements when a value is close to a limit.
const CLOSE: Duration = Duration::from_secs(10);

/// What the monitor can do to the outside world.
// A trait is like an interface in Java: the program uses the real one, the tests a fake one.
pub trait Actions {
    /// Sends a message, now or later. Never waits.
    fn send(&mut self, message: Message);
    /// Asks the system to power off. Returns before the machine stops.
    fn power_off(&mut self) -> io::Result<()>;
}

/// A sensor and the rules applied to it.
struct Watched {
    name: String,
    unit: &'static str,
    sensor: Sensor,
    watch: Watch,
}

/// Watches every sensor of the machine.
pub struct Monitor {
    watched: Vec<Watched>,
    allow_shutdown: bool,
    /// A failed shutdown was already reported.
    failure_reported: bool,
}

impl Monitor {
    /// Finds the sensors under `root`, `/` on a real machine.
    /// Sends a warning for each kind of sensor that is not found.
    pub fn new(root: &Path, allow_shutdown: bool, actions: &mut impl Actions) -> Self {
        let mut watched = Vec::new();
        // `limits` decides the rules, `unit` how the value is displayed.
        let mut add = |name: String, unit, sensor, limits: Limits| {
            watched.push(Watched {
                name,
                unit,
                sensor,
                watch: Watch::new(limits),
            });
        };

        match find_cpu(root) {
            Some(sensor) => add("Processeur".to_owned(), "°C", sensor, CPU),
            None => actions.send(not_found("Processeur")),
        }
        let disks = find_disks(root);
        if disks.is_empty() {
            actions.send(not_found("Disque"));
        }
        for (model, sensor) in disks {
            add(format!("Disque {model}"), "°C", sensor, DISK);
        }
        match find_memory(root) {
            Some(sensor) => add("Mémoire".to_owned(), "%", sensor, MEMORY),
            None => actions.send(not_found("Mémoire")),
        }

        Self {
            watched,
            allow_shutdown,
            failure_reported: false,
        }
    }

    /// Reads every sensor once and reacts. Returns the time to sleep before the next call.
    /// `now`: time since the program started.
    pub fn tick(&mut self, now: Duration, actions: &mut impl Actions) -> Duration {
        for item in &mut self.watched {
            let reading = item.sensor.read();
            let value = reading.as_ref().ok().copied();
            let Some(event) = item.watch.update(value, now) else {
                continue; // nothing to say: by far the most common case
            };
            if let Err(err) = &reading {
                eprintln!("{}: {err}", item.name);
            }
            actions.send(describe(
                event,
                &item.name,
                item.unit,
                value.unwrap_or_default(), // only absent for SensorLost, which does not show it
                self.allow_shutdown,
            ));
        }

        // Checked at every call, not only on the event: a first shutdown may have failed.
        if self.allow_shutdown && self.watched.iter().any(|item| item.watch.is_critical()) {
            self.shut_down(actions);
        } else {
            self.failure_reported = false;
        }

        if self.watched.iter().any(|item| item.watch.is_near()) {
            CLOSE
        } else {
            QUIET
        }
    }

    /// One line per sensor, e.g. `Processeur : 41 °C`. Empty when there is no sensor.
    pub fn status(&mut self) -> String {
        self.watched
            .iter_mut()
            .map(|item| match item.sensor.read() {
                Ok(value) => format!("{} : {value} {}", item.name, item.unit),
                Err(err) => format!("{} : illisible ({err})", item.name),
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn shut_down(&mut self, actions: &mut impl Actions) {
        let Err(err) = actions.power_off() else {
            return;
        };
        if !self.failure_reported {
            self.failure_reported = true;
            actions.send(Message {
                priority: Priority::Critical,
                title: "Arrêt impossible".to_owned(),
                text: err.to_string(),
            });
        }
    }
}

fn not_found(kind: &str) -> Message {
    Message {
        priority: Priority::Warning,
        title: "Capteur introuvable".to_owned(),
        text: format!("{kind} : non surveillé."),
    }
}

/// Words an event for the people who receive it.
fn describe(event: Event, name: &str, unit: &str, value: i32, allow_shutdown: bool) -> Message {
    let value = format!("{value} {unit}");
    let (priority, title, text) = match event {
        Event::Alert if unit == "%" => (
            Priority::Warning,
            "Mémoire presque pleine".to_owned(),
            format!("{value} utilisés"),
        ),
        Event::Alert => (
            Priority::Warning,
            format!("{name} : trop chaud"),
            format!("Température : {value}"),
        ),
        Event::BackToNormal => (
            Priority::Info,
            format!("{name} : retour à la normale"),
            value,
        ),
        Event::Critical if allow_shutdown => (
            Priority::Critical,
            "Arrêt du serveur".to_owned(),
            format!(
                "{name} : {value}. Le serveur s'éteint pour protéger le matériel, \
                 il faudra le rallumer à la main."
            ),
        ),
        Event::Critical => (
            Priority::Critical,
            "Température critique".to_owned(),
            format!("{name} : {value}. Arrêt automatique désactivé : éteindre le serveur."),
        ),
        Event::SensorLost => (
            Priority::Warning,
            format!("{name} : capteur illisible"),
            "Ce composant n'est plus surveillé.".to_owned(),
        ),
    };
    Message {
        priority,
        title,
        text,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::*;

    /// Remembers what the monitor asked for, and does nothing.
    #[derive(Default)]
    struct Fake {
        sent: Vec<Message>,
        power_offs: usize,
        power_off_fails: bool,
    }

    impl Actions for Fake {
        fn send(&mut self, message: Message) {
            self.sent.push(message);
        }

        fn power_off(&mut self) -> io::Result<()> {
            self.power_offs += 1;
            if self.power_off_fails {
                return Err(io::Error::other("refused"));
            }
            Ok(())
        }
    }

    /// A fake machine whose values can change.
    struct Machine {
        root: TempDir,
    }

    impl Machine {
        /// Everything present and cold.
        fn new() -> Self {
            let machine = Self {
                root: tempfile::tempdir().unwrap(),
            };
            machine.write("sys/class/hwmon/hwmon0/name", "coretemp");
            machine.cpu(40);
            machine.add_disk(1, "ST1000", 33);
            machine.memory(20);
            machine
        }

        fn write(&self, path: &str, content: &str) {
            let path = self.root.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }

        fn cpu(&self, degrees: i32) {
            let value = format!("{degrees}000\n");
            self.write("sys/class/hwmon/hwmon0/temp1_input", &value);
        }

        fn disk(&self, number: u32, degrees: i32) {
            let path = format!("sys/class/hwmon/hwmon{number}/temp1_input");
            self.write(&path, &format!("{degrees}000\n"));
        }

        fn add_disk(&self, number: u32, model: &str, degrees: i32) {
            let directory = format!("sys/class/hwmon/hwmon{number}");
            self.write(&format!("{directory}/name"), "drivetemp");
            self.write(&format!("{directory}/device/model"), model);
            self.disk(number, degrees);
        }

        fn memory(&self, used: u32) {
            let text = format!("MemTotal: 100 kB\nMemAvailable: {} kB\n", 100 - used);
            self.write("proc/meminfo", &text);
        }

        fn monitor(&self, allow_shutdown: bool, fake: &mut Fake) -> Monitor {
            Monitor::new(self.root.path(), allow_shutdown, fake)
        }
    }

    /// Calls `tick` every 10 seconds, both ends included. Returns the last pause.
    fn run(monitor: &mut Monitor, fake: &mut Fake, from: u64, to: u64) -> Duration {
        (from..=to)
            .step_by(10)
            .map(|t| monitor.tick(Duration::from_secs(t), fake))
            .last()
            .unwrap()
    }

    fn message(priority: Priority, title: &str, text: &str) -> Message {
        Message {
            priority,
            title: title.to_owned(),
            text: text.to_owned(),
        }
    }

    #[test]
    fn cold_machine_is_quiet() {
        let (machine, mut fake) = (Machine::new(), Fake::default());
        let mut monitor = machine.monitor(true, &mut fake);
        assert_eq!(run(&mut monitor, &mut fake, 0, 600), QUIET);
        assert_eq!(fake.sent, []);
        assert_eq!(fake.power_offs, 0);
    }

    #[test]
    fn warm_processor_is_measured_more_often() {
        let (machine, mut fake) = (Machine::new(), Fake::default());
        let mut monitor = machine.monitor(true, &mut fake);
        machine.cpu(70);
        assert_eq!(run(&mut monitor, &mut fake, 0, 0), CLOSE);
        assert_eq!(fake.sent, []);
    }

    #[test]
    fn hot_processor_sends_a_warning_then_a_return_to_normal() {
        let (machine, mut fake) = (Machine::new(), Fake::default());
        let mut monitor = machine.monitor(true, &mut fake);
        machine.cpu(90);
        run(&mut monitor, &mut fake, 0, 60);
        machine.cpu(74);
        run(&mut monitor, &mut fake, 70, 70);
        assert_eq!(
            fake.sent,
            [
                message(
                    Priority::Warning,
                    "Processeur : trop chaud",
                    "Température : 90 °C"
                ),
                message(Priority::Info, "Processeur : retour à la normale", "74 °C"),
            ]
        );
        assert_eq!(fake.power_offs, 0);
    }

    #[test]
    fn burning_disk_shuts_the_server_down() {
        let (machine, mut fake) = (Machine::new(), Fake::default());
        let mut monitor = machine.monitor(true, &mut fake);
        machine.disk(1, 61);
        run(&mut monitor, &mut fake, 0, 290);
        assert_eq!(fake.power_offs, 0);
        run(&mut monitor, &mut fake, 300, 300);
        assert_eq!(fake.power_offs, 1);
        assert_eq!(fake.sent[0].title, "Disque ST1000 : trop chaud");
        assert_eq!(
            fake.sent[1..],
            [message(
                Priority::Critical,
                "Arrêt du serveur",
                "Disque ST1000 : 61 °C. Le serveur s'éteint pour protéger le matériel, \
                 il faudra le rallumer à la main."
            )]
        );
    }

    #[test]
    fn shutdown_needs_the_permission() {
        let (machine, mut fake) = (Machine::new(), Fake::default());
        let mut monitor = machine.monitor(false, &mut fake);
        machine.disk(1, 61);
        run(&mut monitor, &mut fake, 0, 600);
        assert_eq!(fake.power_offs, 0);
        assert_eq!(
            fake.sent[1..],
            [message(
                Priority::Critical,
                "Température critique",
                "Disque ST1000 : 61 °C. Arrêt automatique désactivé : éteindre le serveur."
            )]
        );
    }

    #[test]
    fn failed_shutdown_is_tried_again_and_reported_once() {
        let (machine, mut fake) = (Machine::new(), Fake::default());
        fake.power_off_fails = true;
        let mut monitor = machine.monitor(true, &mut fake);
        machine.disk(1, 61);
        run(&mut monitor, &mut fake, 0, 320);
        assert_eq!(fake.power_offs, 3); // at 300, 310 and 320 s
        assert_eq!(
            fake.sent[2..],
            [message(Priority::Critical, "Arrêt impossible", "refused")]
        );
    }

    #[test]
    fn cooling_down_cancels_the_shutdown_and_a_new_failure_is_reported() {
        let (machine, mut fake) = (Machine::new(), Fake::default());
        fake.power_off_fails = true;
        let mut monitor = machine.monitor(true, &mut fake);
        machine.disk(1, 61);
        run(&mut monitor, &mut fake, 0, 300);
        machine.disk(1, 58);
        run(&mut monitor, &mut fake, 310, 330);
        assert_eq!(fake.power_offs, 1);

        machine.disk(1, 61);
        run(&mut monitor, &mut fake, 340, 640);
        let failures = fake
            .sent
            .iter()
            .filter(|m| m.title == "Arrêt impossible")
            .count();
        assert_eq!(failures, 2);
    }

    #[test]
    fn full_memory_sends_one_warning() {
        let (machine, mut fake) = (Machine::new(), Fake::default());
        let mut monitor = machine.monitor(true, &mut fake);
        machine.memory(95);
        assert_eq!(run(&mut monitor, &mut fake, 0, 600), QUIET);
        assert_eq!(
            fake.sent,
            [message(
                Priority::Warning,
                "Mémoire presque pleine",
                "95 % utilisés"
            )]
        );
    }

    #[test]
    fn missing_disk_sensor_does_not_stop_the_others() {
        let (machine, mut fake) = (Machine::new(), Fake::default());
        fs::remove_dir_all(machine.root.path().join("sys/class/hwmon/hwmon1")).unwrap();
        let mut monitor = machine.monitor(true, &mut fake);
        machine.cpu(90);
        run(&mut monitor, &mut fake, 0, 60);
        assert_eq!(
            fake.sent[0],
            message(
                Priority::Warning,
                "Capteur introuvable",
                "Disque : non surveillé."
            )
        );
        assert_eq!(fake.sent[1].title, "Processeur : trop chaud");
    }

    #[test]
    fn every_missing_sensor_is_reported() {
        let mut fake = Fake::default();
        let empty = tempfile::tempdir().unwrap();
        let mut monitor = Monitor::new(empty.path(), true, &mut fake);
        assert_eq!(fake.sent.len(), 3);
        assert_eq!(monitor.status(), "");
    }

    #[test]
    fn the_right_disk_is_named() {
        let (machine, mut fake) = (Machine::new(), Fake::default());
        machine.add_disk(2, "WD Blue", 56);
        let mut monitor = machine.monitor(true, &mut fake);
        run(&mut monitor, &mut fake, 0, 0);
        assert_eq!(
            fake.sent,
            [message(
                Priority::Warning,
                "Disque WD Blue : trop chaud",
                "Température : 56 °C"
            )]
        );
    }

    #[test]
    fn broken_sensor_is_reported() {
        let (machine, mut fake) = (Machine::new(), Fake::default());
        let mut monitor = machine.monitor(true, &mut fake);
        machine.write("sys/class/hwmon/hwmon0/temp1_input", "broken");
        run(&mut monitor, &mut fake, 0, 100);
        assert_eq!(
            fake.sent,
            [message(
                Priority::Warning,
                "Processeur : capteur illisible",
                "Ce composant n'est plus surveillé."
            )]
        );
        assert!(monitor.status().starts_with("Processeur : illisible"));
    }
}
