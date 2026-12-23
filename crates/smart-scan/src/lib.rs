//! Warn when a disk starts to fail, from the SMART data read by `smartctl`.

mod error;
mod report;
mod smartctl;

pub use error::Error;
pub use report::{Counters, DiskReport, parse_report};
pub use smartctl::Smartctl;
