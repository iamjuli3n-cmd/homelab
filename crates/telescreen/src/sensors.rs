use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Seek};
use std::path::{Path, PathBuf};

/// Enough for a temperature, and for the first lines of /proc/meminfo.
const BUFFER_SIZE: usize = 256;

/// A small file read again and again.
// It stays open and the buffer is part of the struct: reading allocates no memory.
#[derive(Debug)]
pub struct ValueFile {
    file: File,
    buffer: [u8; BUFFER_SIZE],
}

impl ValueFile {
    /// Opens the file without reading it.
    pub fn open(path: &Path) -> io::Result<Self> {
        Ok(Self {
            file: File::open(path)?,
            buffer: [0; BUFFER_SIZE],
        })
    }

    /// Returns the current content, limited to the first 256 bytes.
    // The returned &str borrows the buffer: the compiler forbids reading again while it is in use.
    pub fn read(&mut self) -> io::Result<&str> {
        // Back to the start: Linux computes a fresh value for each reading from there.
        self.file.rewind()?;
        let mut length = 0;
        while length < BUFFER_SIZE {
            let count = self.file.read(&mut self.buffer[length..])?;
            if count == 0 {
                break; // end of file
            }
            length += count;
        }
        // Only what was just read: the rest of the buffer may hold an older, longer value.
        std::str::from_utf8(&self.buffer[..length])
            .map_err(|err| io::Error::new(ErrorKind::InvalidData, err))
    }
}

/// Something that can be measured.
#[derive(Debug)]
pub enum Sensor {
    /// File in thousandths of a degree.
    Temperature(ValueFile),
    /// /proc/meminfo
    Memory(ValueFile),
}

impl Sensor {
    /// Temperature in °C, or memory used in %.
    pub fn read(&mut self) -> io::Result<i32> {
        let value = match self {
            Sensor::Temperature(file) => parse_millidegrees(file.read()?),
            Sensor::Memory(file) => parse_memory_used(file.read()?),
        };
        value.ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "unexpected sensor value"))
    }
}

/// Finds the temperature of the processor. `root` is `/`, or a temporary directory in tests.
pub fn find_cpu(root: &Path) -> Option<Sensor> {
    let directory = hwmon_directories(root, "coretemp").into_iter().next()?;
    let input = package_input(&directory).unwrap_or_else(|| directory.join("temp1_input"));
    ValueFile::open(&input).ok().map(Sensor::Temperature)
}

/// Finds the disks that give their temperature: model and sensor.
pub fn find_disks(root: &Path) -> Vec<(String, Sensor)> {
    hwmon_directories(root, "drivetemp")
        .into_iter()
        .filter_map(|directory| {
            let file = ValueFile::open(&directory.join("temp1_input")).ok()?;
            let model = read_trimmed(&directory.join("device/model"))
                .unwrap_or_else(|| "inconnu".to_owned()); // shown in the alerts, so in French
            Some((model, Sensor::Temperature(file)))
        })
        .collect()
}

/// Finds the memory information.
pub fn find_memory(root: &Path) -> Option<Sensor> {
    ValueFile::open(&root.join("proc/meminfo"))
        .ok()
        .map(Sensor::Memory)
}

/// Sorted directories of the sensors with this name.
// The hwmon numbers change from one boot to the next: only the `name` file is reliable.
fn hwmon_directories(root: &Path, name: &str) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(root.join("sys/class/hwmon")) else {
        return Vec::new();
    };
    let mut directories: Vec<PathBuf> = entries
        .flatten() // skips the entries that could not be read
        .map(|entry| entry.path())
        .filter(|path| read_trimmed(&path.join("name")).as_deref() == Some(name))
        .collect();
    directories.sort();
    directories
}

/// The `temp<N>_input` of the whole processor, not of a single core.
fn package_input(directory: &Path) -> Option<PathBuf> {
    fs::read_dir(directory).ok()?.flatten().find_map(|entry| {
        let file_name = entry.file_name();
        let sensor = file_name.to_str()?.strip_suffix("_label")?;
        let is_package = read_trimmed(&entry.path())? == "Package id 0";
        is_package.then(|| directory.join(format!("{sensor}_input")))
    })
}

/// Only used at startup, so allocating a String is fine here.
fn read_trimmed(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    Some(text.trim().to_owned())
}

fn parse_millidegrees(text: &str) -> Option<i32> {
    let value: i32 = text.trim().parse().ok()?;
    Some(value.div_euclid(1000)) // rounds down, for negative values too
}

fn parse_memory_used(text: &str) -> Option<i32> {
    let total = meminfo_value(text, "MemTotal:")?;
    let available = meminfo_value(text, "MemAvailable:")?;
    // checked_div gives None when the total is 0, instead of a crash.
    let free_percent = (available * 100).checked_div(total)?;
    i32::try_from(free_percent).ok().map(|free| 100 - free)
}

/// Value in kB of a line such as `MemTotal:        8072456 kB`.
fn meminfo_value(text: &str, key: &str) -> Option<u64> {
    text.lines()
        .find_map(|line| line.strip_prefix(key))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    /// Creates a file and its parent directories under the fake root.
    fn write(root: &TempDir, path: &str, content: &str) {
        let path = root.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    /// Adds a sensor directory, e.g. `sensor(&root, "hwmon2", "coretemp", &[("temp1_input", "45000\n")])`.
    fn sensor(root: &TempDir, directory: &str, name: &str, files: &[(&str, &str)]) {
        let base = format!("sys/class/hwmon/{directory}");
        write(root, &format!("{base}/name"), &format!("{name}\n"));
        for (file, content) in files {
            write(root, &format!("{base}/{file}"), content);
        }
    }

    fn root() -> TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn cpu_is_found_by_name_among_other_sensors() {
        let root = root();
        sensor(&root, "hwmon0", "acpitz", &[("temp1_input", "27800\n")]);
        sensor(&root, "hwmon1", "nouveau", &[("temp1_input", "38000\n")]);
        sensor(&root, "hwmon2", "coretemp", &[("temp1_input", "45000\n")]);
        assert_eq!(find_cpu(root.path()).unwrap().read().unwrap(), 45);
    }

    #[test]
    fn cpu_uses_the_package_temperature() {
        let root = root();
        let files = [
            ("temp1_input", "41000\n"),
            ("temp1_label", "Core 0\n"),
            ("temp2_input", "42000\n"),
            ("temp2_label", "Core 1\n"),
            ("temp3_input", "43000\n"),
            ("temp3_label", "Package id 0\n"),
        ];
        sensor(&root, "hwmon0", "coretemp", &files);
        assert_eq!(find_cpu(root.path()).unwrap().read().unwrap(), 43);
    }

    #[test]
    fn missing_cpu_sensor_is_none() {
        let root = root();
        assert!(find_cpu(root.path()).is_none()); // no hwmon directory at all
        sensor(&root, "hwmon0", "acpitz", &[("temp1_input", "27800\n")]);
        assert!(find_cpu(root.path()).is_none());
    }

    #[test]
    fn every_disk_is_found_with_its_model() {
        let root = root();
        let second = [
            ("temp1_input", "35000\n"),
            ("device/model", "WD Blue       \n"),
        ];
        let first = [("temp1_input", "33000\n"), ("device/model", "ST1000\n")];
        sensor(&root, "hwmon4", "drivetemp", &second);
        sensor(&root, "hwmon3", "drivetemp", &first);
        sensor(&root, "hwmon0", "coretemp", &[("temp1_input", "45000\n")]);

        let disks: Vec<_> = find_disks(root.path())
            .into_iter()
            .map(|(model, mut sensor)| (model, sensor.read().unwrap()))
            .collect();
        assert_eq!(
            disks,
            [("ST1000".to_owned(), 33), ("WD Blue".to_owned(), 35)]
        );
    }

    #[test]
    fn disk_model_has_a_fallback() {
        let root = root();
        sensor(&root, "hwmon0", "drivetemp", &[("temp1_input", "33000\n")]);
        assert_eq!(find_disks(root.path())[0].0, "inconnu");
    }

    #[test]
    fn memory_is_found() {
        let root = root();
        assert!(find_memory(root.path()).is_none());
        write(
            &root,
            "proc/meminfo",
            "MemTotal: 1000 kB\nMemAvailable: 400 kB\n",
        );
        assert_eq!(find_memory(root.path()).unwrap().read().unwrap(), 60);
    }

    #[test]
    fn each_reading_gives_the_new_value() {
        let root = root();
        sensor(&root, "hwmon0", "coretemp", &[("temp1_input", "45000\n")]);
        let mut cpu = find_cpu(root.path()).unwrap();
        assert_eq!(cpu.read().unwrap(), 45);
        write(&root, "sys/class/hwmon/hwmon0/temp1_input", "46000\n");
        assert_eq!(cpu.read().unwrap(), 46);
    }

    #[test]
    fn shorter_value_does_not_keep_old_digits() {
        let root = root();
        write(&root, "value", "100000");
        let mut sensor = Sensor::Temperature(ValueFile::open(&root.path().join("value")).unwrap());
        assert_eq!(sensor.read().unwrap(), 100);
        write(&root, "value", "9000");
        assert_eq!(sensor.read().unwrap(), 9);
    }

    #[test]
    fn long_file_is_cut_at_the_buffer_size() {
        let root = root();
        write(&root, "long", &"x".repeat(1000));
        let mut file = ValueFile::open(&root.path().join("long")).unwrap();
        assert_eq!(file.read().unwrap().len(), 256);
    }

    #[test]
    fn unexpected_content_is_an_error() {
        let root = root();
        fs::write(root.path().join("text"), "abc").unwrap();
        fs::write(root.path().join("binary"), [0xff, 0xfe]).unwrap();
        for name in ["text", "binary"] {
            let file = ValueFile::open(&root.path().join(name)).unwrap();
            let err = Sensor::Temperature(file).read().unwrap_err();
            assert_eq!(err.kind(), ErrorKind::InvalidData);
        }
    }

    #[test]
    fn millidegrees_are_rounded_down() {
        assert_eq!(parse_millidegrees("45999\n"), Some(45));
        assert_eq!(parse_millidegrees("-5000"), Some(-5));
        assert_eq!(parse_millidegrees("abc"), None);
        assert_eq!(parse_millidegrees(""), None);
    }

    #[test]
    fn memory_used_is_a_percentage() {
        let text = "MemTotal: 8000000 kB\nMemFree: 500000 kB\nMemAvailable: 2000000 kB\n";
        assert_eq!(parse_memory_used(text), Some(75));
    }

    #[test]
    fn incomplete_memory_information_is_none() {
        assert_eq!(parse_memory_used("MemTotal: 8000000 kB\n"), None);
        assert_eq!(
            parse_memory_used("MemTotal: 0 kB\nMemAvailable: 0 kB\n"),
            None
        );
    }

    #[test]
    fn first_256_bytes_of_meminfo_are_enough() {
        // Start of the file on a Debian machine with 8 GB.
        let text = "\
MemTotal:        8072456 kB
MemFree:         5981132 kB
MemAvailable:    6794008 kB
Buffers:           74132 kB
Cached:           941800 kB
SwapCached:            0 kB
Active:           978216 kB
Inactive:         741124 kB
Active(anon):     758904 kB
Inactive(anon):        0 kB
";
        assert_eq!(parse_memory_used(&text[..256]), Some(16));
    }
}
