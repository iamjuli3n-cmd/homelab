use std::path::PathBuf;

/// Errors returned by this crate.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The output of `smartctl` is not the expected JSON.
    #[error("smartctl printed invalid json")]
    Json(#[source] serde_json::Error),

    /// Without a serial number, the disk cannot be recognised from one run to the next.
    #[error("the disk does not report a serial number")]
    MissingSerial,

    /// Some USB enclosures hide the SMART data; NVMe disks use another format.
    #[error("the disk does not report ata smart attributes")]
    NoSmartData,

    /// `smartctl` could not be started, usually because it is not installed.
    #[error("could not run smartctl")]
    Launch(#[source] std::io::Error),

    /// `smartctl` ran but could not do what was asked, e.g. permission denied.
    #[error("smartctl failed: {0}")]
    Smartctl(String),

    /// The state file exists but could not be read.
    // A field named `source` is automatically the cause of the error.
    #[error("could not read {}", .path.display())]
    ReadState {
        /// The state file.
        path: PathBuf,
        /// Why it failed.
        source: std::io::Error,
    },

    /// The content of the state file is not valid.
    #[error("invalid state file {}", .path.display())]
    ParseState {
        /// The state file.
        path: PathBuf,
        /// Why it failed.
        source: serde_json::Error,
    },

    /// The state file could not be written.
    #[error("could not write {}", .path.display())]
    WriteState {
        /// The state file.
        path: PathBuf,
        /// Why it failed.
        source: std::io::Error,
    },
}
