use serde::{Deserialize, Serialize};

use crate::Error;

/// Error counters of a disk. `None`: the disk does not report this attribute.
// Serialize too: these values are saved between two runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Counters {
    /// Bad sectors already replaced by spare ones (attribute 5).
    pub reallocated: Option<u64>,
    /// Unstable sectors waiting to be checked (attribute 197).
    pub pending: Option<u64>,
    /// Sectors that could not be read or written (attribute 198).
    pub uncorrectable: Option<u64>,
    /// Transfer errors, usually caused by a bad cable (attribute 199).
    pub crc_errors: Option<u64>,
}

/// What one disk says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskReport {
    /// Serial number, used to recognise the disk.
    pub serial: String,
    /// Commercial model name.
    pub model: String,
    /// Overall health self-assessment: `Some(false)` means the disk expects to fail.
    pub passed: Option<bool>,
    /// Temperature in °C.
    pub temperature: Option<i64>,
    /// Error counters.
    pub counters: Counters,
}

// The Raw* structs mirror the JSON of smartctl. serde ignores the fields that are not listed,
// and an Option field that is absent from the JSON becomes None.
#[derive(Deserialize)]
struct RawReport {
    serial_number: Option<String>,
    model_name: Option<String>,
    smart_status: Option<RawStatus>,
    temperature: Option<RawTemperature>,
    ata_smart_attributes: Option<RawAttributes>,
}

#[derive(Deserialize)]
struct RawStatus {
    passed: Option<bool>,
}

#[derive(Deserialize)]
struct RawTemperature {
    current: Option<i64>,
}

#[derive(Deserialize)]
struct RawAttributes {
    table: Vec<RawAttribute>,
}

#[derive(Deserialize)]
struct RawAttribute {
    id: u8,
    raw: RawValue,
}

#[derive(Deserialize)]
struct RawValue {
    value: u64,
}

impl RawAttributes {
    /// The real counter of an attribute, not its normalised 0-200 `value`.
    fn counter(&self, id: u8) -> Option<u64> {
        // find returns an Option: map only runs when the attribute exists.
        self.table.iter().find(|a| a.id == id).map(|a| a.raw.value)
    }
}

/// Reads the JSON printed by `smartctl --json -a <device>`.
pub fn parse_report(json: &str) -> Result<DiskReport, Error> {
    let raw: RawReport = serde_json::from_str(json).map_err(Error::Json)?;

    // filter turns Some("") into None; ok_or turns None into an error.
    let serial = raw
        .serial_number
        .filter(|s| !s.is_empty())
        .ok_or(Error::MissingSerial)?;
    let attributes = raw.ata_smart_attributes.ok_or(Error::NoSmartData)?;

    Ok(DiskReport {
        serial,
        model: raw.model_name.unwrap_or_else(|| "unknown model".to_owned()),
        // and_then flattens Option<Option<bool>> into Option<bool>.
        passed: raw.smart_status.and_then(|s| s.passed),
        // Not attribute 194: some disks pack several numbers into its raw value.
        temperature: raw.temperature.and_then(|t| t.current),
        counters: Counters {
            reallocated: attributes.counter(5),
            pending: attributes.counter(197),
            uncorrectable: attributes.counter(198),
            crc_errors: attributes.counter(199),
        },
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    // Real capture of a healthy disk, embedded in the test binary at compile time.
    const HEALTHY: &str = include_str!("../tests/fixtures/healthy.json");

    /// Small valid report; each test changes only the part it is about.
    fn sample() -> Value {
        json!({
            "serial_number": "S1",
            "model_name": "ST1000",
            "smart_status": { "passed": true },
            "temperature": { "current": 32 },
            "ata_smart_attributes": { "table": [
                { "id": 5, "value": 100, "raw": { "value": 8 } },
                { "id": 197, "value": 99, "raw": { "value": 1 } },
                { "id": 198, "value": 98, "raw": { "value": 2 } }
            ] }
        })
    }

    /// The sample without one of its top-level keys.
    fn sample_without(key: &str) -> String {
        let mut value = sample();
        value.as_object_mut().unwrap().remove(key).unwrap();
        value.to_string()
    }

    #[test]
    fn reads_a_real_healthy_disk() {
        let report = parse_report(HEALTHY).unwrap();
        assert_eq!(
            report,
            DiskReport {
                serial: "TESTSERIAL1".to_owned(),
                model: "ST1000DM003-1SB102".to_owned(),
                passed: Some(true),
                temperature: Some(33),
                counters: Counters {
                    reallocated: Some(0),
                    pending: Some(0),
                    uncorrectable: Some(0),
                    crc_errors: Some(0),
                },
            }
        );
    }

    #[test]
    fn counters_come_from_the_raw_value() {
        let counters = parse_report(&sample().to_string()).unwrap().counters;
        assert_eq!(counters.reallocated, Some(8));
        assert_eq!(counters.pending, Some(1));
        assert_eq!(counters.uncorrectable, Some(2));
    }

    #[test]
    fn absent_attribute_is_none() {
        let counters = parse_report(&sample().to_string()).unwrap().counters;
        assert_eq!(counters.crc_errors, None);
    }

    #[test]
    fn temperature_is_optional() {
        let report = parse_report(&sample_without("temperature")).unwrap();
        assert_eq!(report.temperature, None);
    }

    #[test]
    fn health_status_is_optional() {
        let report = parse_report(&sample_without("smart_status")).unwrap();
        assert_eq!(report.passed, None);
    }

    #[test]
    fn reads_a_failing_health_status() {
        let mut value = sample();
        value["smart_status"]["passed"] = json!(false);
        assert_eq!(
            parse_report(&value.to_string()).unwrap().passed,
            Some(false)
        );
    }

    #[test]
    fn model_has_a_fallback() {
        let report = parse_report(&sample_without("model_name")).unwrap();
        assert_eq!(report.model, "unknown model");
    }

    #[test]
    fn serial_is_required() {
        let result = parse_report(&sample_without("serial_number"));
        assert!(matches!(result, Err(Error::MissingSerial)));
    }

    #[test]
    fn empty_serial_is_rejected() {
        let mut value = sample();
        value["serial_number"] = json!("");
        let result = parse_report(&value.to_string());
        assert!(matches!(result, Err(Error::MissingSerial)));
    }

    #[test]
    fn smart_attributes_are_required() {
        let result = parse_report(&sample_without("ata_smart_attributes"));
        assert!(matches!(result, Err(Error::NoSmartData)));
    }

    #[test]
    fn invalid_json_is_rejected() {
        assert!(matches!(parse_report("not json"), Err(Error::Json(_))));
    }
}
