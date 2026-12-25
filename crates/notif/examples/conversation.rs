//! Asks a question with the real bot, then waits for a button and for a reply.
//! Needs `TELEGRAM_BOT_TOKEN` and `TELEGRAM_CHAT_ID`. Run with:
//! `cargo run -p notif --example conversation`

use std::error::Error;
use std::time::Duration;

use notif::{Answer, Choice, Notification, Priority, TelegramClient};

fn main() -> Result<(), Box<dyn Error>> {
    let client = TelegramClient::from_env()?;
    let question = Notification::new(
        "Essai",
        "Appuie sur un bouton, puis réponds à ce message avec un texte.",
    )
    .with_priority(Priority::Warning);
    let choices =
        [("Matrix (1999)", "1:0"), ("Aucun de ces titres", "1:none")].map(|(label, data)| Choice {
            label: label.to_owned(),
            data: data.to_owned(),
        });
    let id = client.ask(&question, "essai", &choices)?;
    println!("question sent, waiting for a button and a reply...");

    let (mut offset, mut pressed, mut replied) = (0, false, false);
    while !(pressed && replied) {
        let (next, answers) = client.answers(offset, Duration::from_secs(50))?;
        offset = next;
        for answer in answers {
            println!("{answer:?}");
            match answer {
                Answer::Choice { message_id, .. } if message_id == id => pressed = true,
                Answer::Text { in_reply_to, .. } if in_reply_to == Some(id) => replied = true,
                _ => println!("  (not about this question)"),
            }
        }
    }
    client.close(id, "✅ Essai terminé")?;
    // Confirms the last answers, so that they are not received again next time.
    client.answers(offset, Duration::ZERO)?;
    println!("question closed");
    Ok(())
}
