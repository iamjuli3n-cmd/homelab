use std::fmt;
use std::time::Duration;

use serde_json::{Value, json};

use crate::{Error, Notification, Priority};

/// Base URL of the official Telegram Bot API.
pub const DEFAULT_API_BASE: &str = "https://api.telegram.org";

// A dead network must not hang a cron job forever.
const TIMEOUT: Duration = Duration::from_secs(15);

/// Sends notifications to one Telegram chat through a bot.
// No #[derive(Debug)]: the derived version would print the token. See the manual impl below.
pub struct TelegramClient {
    http: reqwest::blocking::Client, // reused between sends (keeps the TLS connection pool)
    api_base: String,
    bot_token: String,
    chat_id: String,
}

impl TelegramClient {
    /// Builds a client for the official API, with a 15 second timeout.
    pub fn new(bot_token: impl Into<String>, chat_id: impl Into<String>) -> Result<Self, Error> {
        let http = reqwest::blocking::Client::builder()
            .timeout(TIMEOUT)
            .build()
            // map_err converts reqwest's error into ours; `?` returns early if it is an Err.
            .map_err(|e| Error::HttpClient(e.without_url()))?;

        Ok(Self {
            http,
            api_base: DEFAULT_API_BASE.to_owned(),
            bot_token: bot_token.into(),
            chat_id: chat_id.into(),
        })
    }

    /// Uses another API base URL (used by tests to target a mock server).
    /// A trailing `/` is removed.
    pub fn with_api_base(mut self, api_base: impl Into<String>) -> Self {
        let api_base: String = api_base.into();
        // trim_end_matches borrows a slice of api_base; to_owned() copies it into a new String.
        self.api_base = api_base.trim_end_matches('/').to_owned();
        self
    }

    /// Sends the notification, rendered with `Notification::render(hostname)`.
    pub fn send(&self, notification: &Notification, hostname: &str) -> Result<(), Error> {
        let response = self
            .http
            .post(self.send_message_url())
            .json(&self.request_body(notification, hostname)) // serializes + sets content-type
            .send() // blocking: waits for the answer
            .map_err(|e| Error::Request(e.without_url()))?;

        let status = response.status();
        if status.is_success() {
            return Ok(());
        }

        // Error body unreadable? Fall back to an empty description rather than failing twice.
        let body = response.text().unwrap_or_default();
        Err(Error::Rejected {
            status: status.as_u16(),
            description: api_description(&body),
        })
    }

    fn send_message_url(&self) -> String {
        format!("{}/bot{}/sendMessage", self.api_base, self.bot_token)
    }

    fn request_body(&self, notification: &Notification, hostname: &str) -> Value {
        json!({
            "chat_id": self.chat_id,
            "text": notification.render(hostname),
            // Info arrives without sound; warnings and criticals ring.
            "disable_notification": notification.priority == Priority::Info,
        })
    }
}

/// Telegram errors look like `{"ok":false,"error_code":401,"description":"Unauthorized"}`.
/// Returns that description, or the raw body if it is not such JSON.
fn api_description(body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok() // Result -> Option: parsing errors just mean "not Telegram JSON"
        .and_then(|v| v.get("description")?.as_str().map(str::to_owned))
        .unwrap_or_else(|| body.to_owned())
}

// Hand-written Debug: same shape as the derived one, but the token is never printed.
impl fmt::Debug for TelegramClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TelegramClient")
            .field("api_base", &self.api_base)
            .field("chat_id", &self.chat_id)
            .field("bot_token", &"<redacted>")
            .finish() // the `http` field is skipped on purpose
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client() -> TelegramClient {
        TelegramClient::new("TOKEN", "42").unwrap()
    }

    #[test]
    fn builds_official_send_message_url() {
        assert_eq!(
            client().send_message_url(),
            "https://api.telegram.org/botTOKEN/sendMessage"
        );
    }

    #[test]
    fn custom_api_base_drops_trailing_slash() {
        let client = client().with_api_base("http://localhost:1234/");
        assert_eq!(
            client.send_message_url(),
            "http://localhost:1234/botTOKEN/sendMessage"
        );
    }

    #[test]
    fn warning_body_rings() {
        let n = Notification::new("Disk", "sdb").with_priority(Priority::Warning);
        assert_eq!(
            client().request_body(&n, "tower"),
            json!({
                "chat_id": "42",
                "text": "⚠️ [tower] Disk\n\nsdb",
                "disable_notification": false,
            })
        );
    }

    #[test]
    fn info_body_is_silent() {
        let n = Notification::new("Backup", "done");
        assert_eq!(
            client().request_body(&n, "tower")["disable_notification"],
            true
        );
    }

    #[test]
    fn critical_body_rings() {
        let n = Notification::new("Disk", "dead").with_priority(Priority::Critical);
        assert_eq!(
            client().request_body(&n, "tower")["disable_notification"],
            false
        );
    }

    #[test]
    fn debug_output_hides_the_token() {
        let client = TelegramClient::new("SECRET123", "42").unwrap();
        let debug = format!("{client:?}");
        assert!(debug.contains("<redacted>"));
        assert!(debug.contains("\"42\""));
        assert!(!debug.contains("SECRET123"));
    }
}
