//! Watch the temperatures and the memory of the server with as few resources as possible.

mod sensors;

pub use sensors::{Sensor, ValueFile, find_cpu, find_disks, find_memory};
