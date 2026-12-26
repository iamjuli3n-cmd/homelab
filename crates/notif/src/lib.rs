//! Send homelab alerts to Telegram.

// Modules are private: users go through the re-exports below,
// so the internal file layout can change without breaking them.
mod conversation;
mod error;
mod notification;
mod priority;
mod telegram;

pub use conversation::{Answer, Choice};
pub use error::Error;
pub use notification::Notification;
pub use priority::{ParsePriorityError, Priority};
pub use telegram::{DEFAULT_API_BASE, ENV_BOT_TOKEN, ENV_CHAT_ID, TelegramClient};
