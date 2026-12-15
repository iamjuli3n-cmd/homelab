//! Manual test with a real bot:
//! set TELEGRAM_BOT_TOKEN and TELEGRAM_CHAT_ID, then `cargo run -p notif --example send`.

use notif::{Notification, TelegramClient};

// Box<dyn Error>: "any error type" — fine for a small program, `?` converts everything into it.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Reading the environment is fine; writing to it (set_var) is unsafe in edition 2024.
    let token = std::env::var("TELEGRAM_BOT_TOKEN")?;
    let chat_id = std::env::var("TELEGRAM_CHAT_ID")?;

    let client = TelegramClient::new(token, chat_id)?;
    client.send(
        &Notification::new("notif", "hello from the send example"),
        "example",
    )?;

    println!("sent");
    Ok(())
}
