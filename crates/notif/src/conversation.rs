//! Questions with buttons, and the reading of their answers.

use std::time::Duration;

use serde_json::{Value, json};

use crate::telegram::TIMEOUT;
use crate::{Error, Notification, TelegramClient};

/// Longest button data accepted by Telegram, in bytes.
const MAX_DATA_BYTES: usize = 64;

/// A button under a question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// Text of the button.
    pub label: String,
    /// What comes back when the button is pressed: 1 to 64 bytes, never shown.
    pub data: String,
}

/// Something the user did in the chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// A button was pressed.
    Choice {
        /// The question, as returned by `ask`.
        message_id: i64,
        /// Data of the button.
        data: String,
    },
    /// A text was written.
    Text {
        /// The message it replies to, if any.
        in_reply_to: Option<i64>,
        /// The text itself.
        text: String,
    },
}

// A second impl block for the same type: sending stays in telegram.rs, conversations are here.
impl TelegramClient {
    /// Sends the notification with one button per line. Returns the id of the message.
    pub fn ask(
        &self,
        notification: &Notification,
        hostname: &str,
        choices: &[Choice],
    ) -> Result<i64, Error> {
        // len() counts bytes, not characters: exactly the limit of Telegram.
        if let Some(choice) = choices
            .iter()
            .find(|choice| !(1..=MAX_DATA_BYTES).contains(&choice.data.len()))
        {
            return Err(Error::InvalidChoice(choice.label.clone()));
        }

        // A list of lines, each one a list of buttons.
        let lines: Vec<Value> = choices
            .iter()
            .map(|choice| json!([{ "text": choice.label, "callback_data": choice.data }]))
            .collect();
        self.send_with(notification, hostname, json!({ "inline_keyboard": lines }))
    }

    /// Sends the notification and opens the reply field on the phone, so that the user only has
    /// to type. Returns the id of the message.
    ///
    /// `example`: shown in the empty field, 1 to 64 characters.
    ///
    /// Telegram does not allow editing such a message: it cannot be given to `close`.
    pub fn ask_text(
        &self,
        notification: &Notification,
        hostname: &str,
        example: &str,
    ) -> Result<i64, Error> {
        let reply = json!({ "force_reply": true, "input_field_placeholder": example });
        self.send_with(notification, hostname, reply)
    }

    /// Sends a message with something to answer. Returns its id.
    fn send_with(
        &self,
        notification: &Notification,
        hostname: &str,
        reply_markup: Value,
    ) -> Result<i64, Error> {
        let mut body = self.request_body(notification, hostname);
        body["reply_markup"] = reply_markup;
        self.call("sendMessage", &body, TIMEOUT)?["message_id"]
            .as_i64()
            .ok_or(Error::InvalidAnswer)
    }

    /// Waits up to `wait` for answers. Returns the next offset, to give back at the next call:
    /// this is how Telegram knows that the answers were received. Start with 0.
    ///
    /// Only answers from the configured chat are returned; its id must be a number.
    ///
    /// Two limits of Telegram:
    /// - answers are kept for 24 hours only;
    /// - only one program at a time can read the answers of a bot, the other one gets
    ///   `Rejected` with status 409.
    pub fn answers(&self, offset: i64, wait: Duration) -> Result<(i64, Vec<Answer>), Error> {
        let body = json!({
            "offset": offset,
            "timeout": wait.as_secs(), // Telegram answers as soon as something happens
            "allowed_updates": ["message", "callback_query"],
        });
        let result = self.call("getUpdates", &body, request_timeout(wait))?;
        let updates = result.as_array().ok_or(Error::InvalidAnswer)?;

        let mut next = offset;
        let mut answers = Vec::new();
        for update in updates {
            // Counted even when skipped: otherwise Telegram would send it again forever.
            if let Some(id) = update["update_id"].as_i64() {
                next = next.max(id + 1);
            }
            if let Some(answer) = self.pressed(update).or_else(|| self.written(update)) {
                answers.push(answer);
            }
        }
        Ok((next, answers))
    }

    /// Replaces the text of a question and removes its buttons: this is how the user sees that
    /// the answer was received. Closing twice with the same text does nothing.
    pub fn close(&self, message_id: i64, text: &str) -> Result<(), Error> {
        let body = json!({
            "chat_id": self.chat_id,
            "message_id": message_id,
            "text": text,
            // Explicit: Telegram does not document what happens to the buttons without it.
            "reply_markup": { "inline_keyboard": [] },
        });
        match self.post("editMessageText", &body, TIMEOUT) {
            // A button pressed twice closes the question twice: the result is the expected one.
            Err(Error::Rejected { description, .. })
                if description.contains("message is not modified") =>
            {
                Ok(())
            }
            result => result.map(drop),
        }
    }

    /// Reads a button press. `?` leaves with None as soon as a field is missing.
    fn pressed(&self, update: &Value) -> Option<Answer> {
        let query = update.get("callback_query")?;
        let message = query.get("message")?;
        if !self.is_our_chat(message) {
            return None;
        }
        // Without this, the phone shows a progress bar on the button.
        // A failure is ignored: the answer itself was received.
        let acknowledgement = json!({ "callback_query_id": query["id"] });
        let _ = self.post("answerCallbackQuery", &acknowledgement, TIMEOUT);

        Some(Answer::Choice {
            message_id: message.get("message_id")?.as_i64()?,
            data: query.get("data")?.as_str()?.to_owned(),
        })
    }

    /// Reads a text message.
    fn written(&self, update: &Value) -> Option<Answer> {
        let message = update.get("message")?;
        if !self.is_our_chat(message) {
            return None;
        }
        Some(Answer::Text {
            in_reply_to: message["reply_to_message"]["message_id"].as_i64(),
            text: message.get("text")?.as_str()?.to_owned(),
        })
    }

    /// Anybody can write to a bot: everything outside the configured chat is ignored.
    fn is_our_chat(&self, message: &Value) -> bool {
        message["chat"]["id"]
            .as_i64()
            .is_some_and(|id| id.to_string() == self.chat_id)
    }
}

/// Telegram holds the request for `wait`: ours must last longer.
fn request_timeout(wait: Duration) -> Duration {
    wait + TIMEOUT
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_lasts_longer_than_the_wait() {
        assert_eq!(
            request_timeout(Duration::from_secs(50)),
            Duration::from_secs(65)
        );
    }
}
