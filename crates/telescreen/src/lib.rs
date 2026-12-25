//! Watch the temperatures and the memory of the server with as few resources as possible.

mod monitor;
mod outbox;
mod sensors;
mod watch;

pub use monitor::{Actions, Monitor};
pub use outbox::{Message, Outbox, Priority};
pub use sensors::{Sensor, ValueFile, find_cpu, find_disks, find_memory};
pub use watch::{CPU, DISK, Event, Limits, MEMORY, Watch};
