//! Warn when a disk starts to fail, from the SMART data read by `smartctl`.

mod error;
mod recap;
mod report;
mod rules;
mod smartctl;
mod state;

pub use error::Error;
pub use recap::recap;
pub use report::{Counters, DiskReport, parse_report};
pub use rules::{COOL_AT, HOT_ABOVE, Reading, evaluate};
pub use smartctl::Smartctl;
pub use state::{DiskState, State};
