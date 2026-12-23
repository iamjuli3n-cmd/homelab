use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::Counters;

/// What is remembered from one run to the next.
// BTreeMap/BTreeSet rather than HashMap/HashSet: keys stay sorted, so the order is predictable.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct State {
    /// Known disks, by serial number: device names such as /dev/sdb can change after a reboot.
    pub disks: BTreeMap<String, DiskState>,
    /// Devices that could not be read, already reported.
    pub unreadable: BTreeSet<String>,
}

/// Last known situation of a disk. The flags are true once the problem has been reported.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DiskState {
    /// Commercial model name.
    pub model: String,
    /// Last known error counters.
    pub counters: Counters,
    /// The disk reports that it is failing.
    pub failing: bool,
    /// The disk is too hot.
    pub hot: bool,
    /// The disk is no longer detected.
    pub missing: bool,
}
