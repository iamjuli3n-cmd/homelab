//! Manual test with a real bot:
//! set TELEGRAM_BOT_TOKEN and TELEGRAM_CHAT_ID, then `cargo run -p notif --example send`.

use notif::{Notification, TelegramClient};

// Box<dyn Error>: "any error type" — fine for a small program, `?` converts everything into it.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = TelegramClient::from_env()?;
    client.send(
        &Notification::new("notif", "hello from the send example"),
        "example",
    )?;

    println!("sent");
    Ok(())
}
