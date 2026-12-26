use std::fmt;
use std::time::Duration;

use reqwest::blocking::Response;
use serde_json::{Value, json};

use crate::{Error, Notification, Priority};

/// Base URL of the official Telegram Bot API.
pub const DEFAULT_API_BASE: &str = "https://api.telegram.org";

/// Environment variable holding the bot token.
pub const ENV_BOT_TOKEN: &str = "TELEGRAM_BOT_TOKEN";
/// Environment variable holding the chat id.
pub const ENV_CHAT_ID: &str = "TELEGRAM_CHAT_ID";

// A dead network must not hang a cron job forever.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(15);

/// Sends notifications to one Telegram chat through a bot.
// No #[derive(Debug)]: the derived version would print the token. See the manual impl below.
pub struct TelegramClient {
    http: reqwest::blocking::Client, // reused between sends (keeps the TLS connection pool)
    api_base: String,
    bot_token: String,
    pub(crate) chat_id: String,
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

    /// Builds a client from `TELEGRAM_BOT_TOKEN` and `TELEGRAM_CHAT_ID`.
    pub fn from_env() -> Result<Self, Error> {
        // .ok(): an absent or non-UTF-8 variable becomes None, handled like "missing".
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    /// Builds a client from any key → value source. `from_env` uses the real environment,
    /// tests pass a closure over a `HashMap`.
    // Dependency injection: the caller decides where values come from,
    // so tests never have to touch the real (process-wide) environment.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, Error> {
        // Token first: with nothing configured, the error names the token.
        let bot_token = required(&lookup, ENV_BOT_TOKEN)?;
        let chat_id = required(&lookup, ENV_CHAT_ID)?;
        Self::new(bot_token, chat_id)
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
        let body = self.request_body(notification, hostname);
        self.post("sendMessage", &body, TIMEOUT).map(drop) // the content of the answer is not needed
    }

    /// Calls a method of the API. Any status other than a success is an error.
    pub(crate) fn post(
        &self,
        method: &str,
        body: &Value,
        timeout: Duration,
    ) -> Result<Response, Error> {
        let response = self
            .http
            .post(self.method_url(method))
            .timeout(timeout)
            .json(body) // serializes + sets content-type
            .send() // blocking: waits for the answer
            .map_err(|e| Error::Request(e.without_url()))?;

        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }

        // Error body unreadable? Fall back to an empty description rather than failing twice.
        let body = response.text().unwrap_or_default();
        Err(Error::Rejected {
            status: status.as_u16(),
            description: api_description(&body),
        })
    }

    /// Same as `post`, and returns the `result` field of the answer.
    pub(crate) fn call(
        &self,
        method: &str,
        body: &Value,
        timeout: Duration,
    ) -> Result<Value, Error> {
        let answer = self
            .post(method, body, timeout)?
            .text()
            .map_err(|e| Error::Request(e.without_url()))?;
        let mut answer: Value = serde_json::from_str(&answer).map_err(|_| Error::InvalidAnswer)?;
        // take() moves the value out instead of copying it.
        answer
            .get_mut("result")
            .map(Value::take)
            .ok_or(Error::InvalidAnswer)
    }

    fn method_url(&self, method: &str) -> String {
        format!("{}/bot{}/{method}", self.api_base, self.bot_token)
    }

    pub(crate) fn request_body(&self, notification: &Notification, hostname: &str) -> Value {
        json!({
            "chat_id": self.chat_id,
            "text": notification.render(hostname),
            // Info arrives without sound; warnings and criticals ring.
            "disable_notification": notification.priority == Priority::Info,
        })
    }
}

/// Looks `name` up and returns its trimmed value, or `MissingSetting` if absent or blank.
// `&impl Fn`: borrows the closure, so from_lookup can call it twice.
fn required(lookup: &impl Fn(&str) -> Option<String>, name: &'static str) -> Result<String, Error> {
    lookup(name)
        .map(|value| value.trim().to_owned()) // Option<String> -> Option<String> without spaces
        .filter(|value| !value.is_empty()) // Some("") becomes None
        .ok_or(Error::MissingSetting(name)) // Option -> Result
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
    use std::collections::HashMap;

    use super::*;

    fn client() -> TelegramClient {
        TelegramClient::new("TOKEN", "42").unwrap()
    }

    #[test]
    fn builds_official_send_message_url() {
        assert_eq!(
            client().method_url("sendMessage"),
            "https://api.telegram.org/botTOKEN/sendMessage"
        );
    }

    #[test]
    fn custom_api_base_drops_trailing_slash() {
        let client = client().with_api_base("http://localhost:1234/");
        assert_eq!(
            client.method_url("sendMessage"),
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

    /// Fake environment: a closure over a HashMap, so no real variable is ever read or written.
    // `move` gives the closure ownership of the map; `impl Fn` hides the closure's unnamed type.
    fn fake_env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |name| map.get(name).cloned()
    }

    #[test]
    fn from_lookup_reads_both_settings() {
        let client =
            TelegramClient::from_lookup(fake_env(&[(ENV_BOT_TOKEN, "T"), (ENV_CHAT_ID, "42")]))
                .unwrap();
        assert_eq!(
            client.method_url("sendMessage"),
            "https://api.telegram.org/botT/sendMessage"
        );
    }

    #[test]
    fn from_lookup_trims_values() {
        let client = TelegramClient::from_lookup(fake_env(&[
            (ENV_BOT_TOKEN, "  T  "),
            (ENV_CHAT_ID, " 42 "),
        ]))
        .unwrap();
        assert_eq!(
            client.method_url("sendMessage"),
            "https://api.telegram.org/botT/sendMessage"
        );
        assert!(format!("{client:?}").contains("chat_id: \"42\""));
    }

    #[test]
    fn missing_token_is_reported() {
        let result = TelegramClient::from_lookup(fake_env(&[(ENV_CHAT_ID, "42")]));
        // Error is not PartialEq (it may hold a reqwest::Error), so match the variant instead.
        assert!(matches!(
            result,
            Err(Error::MissingSetting("TELEGRAM_BOT_TOKEN"))
        ));
    }

    #[test]
    fn missing_chat_id_is_reported() {
        let result = TelegramClient::from_lookup(fake_env(&[(ENV_BOT_TOKEN, "T")]));
        assert!(matches!(
            result,
            Err(Error::MissingSetting("TELEGRAM_CHAT_ID"))
        ));
    }

    #[test]
    fn blank_token_counts_as_missing() {
        let result =
            TelegramClient::from_lookup(fake_env(&[(ENV_BOT_TOKEN, "   "), (ENV_CHAT_ID, "42")]));
        assert!(matches!(
            result,
            Err(Error::MissingSetting("TELEGRAM_BOT_TOKEN"))
        ));
    }

    #[test]
    fn empty_environment_reports_token_first() {
        let result = TelegramClient::from_lookup(fake_env(&[]));
        assert!(matches!(
            result,
            Err(Error::MissingSetting("TELEGRAM_BOT_TOKEN"))
        ));
    }

    #[test]
    fn missing_setting_message_names_the_variable() {
        assert_eq!(
            Error::MissingSetting(ENV_CHAT_ID).to_string(),
            "environment variable `TELEGRAM_CHAT_ID` is missing or empty"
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
