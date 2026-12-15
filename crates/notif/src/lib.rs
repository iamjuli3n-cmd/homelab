//! Send homelab alerts to Telegram.

// Modules are private: users go through the re-exports below,
// so the internal file layout can change without breaking them.
mod notification;
mod priority;

pub use notification::Notification;
pub use priority::{ParsePriorityError, Priority};
