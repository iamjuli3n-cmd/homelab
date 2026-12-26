//! Asks a question with the real bot: the answer is a button, or a text typed by hand.
//! Needs `TELEGRAM_BOT_TOKEN` and `TELEGRAM_CHAT_ID`. Run with:
//! `cargo run -p notif --example conversation`

use std::error::Error;
use std::time::Duration;

use notif::{Answer, Choice, Notification, Priority, TelegramClient};

const HOSTNAME: &str = "essai";

fn main() -> Result<(), Box<dyn Error>> {
    let client = TelegramClient::from_env()?;
    let question = Notification::new("Quel est ce film ?", "matrix.mkv (ceci est un essai)")
        .with_priority(Priority::Warning);
    let choices = [
        ("Matrix (1999)", "0"),
        ("Matrix Reloaded (2003)", "1"),
        ("✏️ Écrire le titre", "write"),
    ]
    .map(|(label, data)| Choice {
        label: label.to_owned(),
        data: data.to_owned(),
    });
    let id = client.ask(&question, HOSTNAME, &choices)?;
    println!("question sent, waiting for the answer...");

    let mut offset = 0;
    let mut writing = false;
    let mut chosen = None;
    while chosen.is_none() {
        let (next, answers) = client.answers(offset, Duration::from_secs(50))?;
        offset = next;
        for answer in answers {
            println!("{answer:?}");
            match answer {
                Answer::Choice { message_id, data } if message_id == id => {
                    let pressed = choices.iter().find(|choice| choice.data == data);
                    if data != "write" {
                        chosen = pressed.map(|choice| choice.label.clone());
                    } else if !writing {
                        writing = true;
                        client.close(id, "✏️ matrix.mkv : j'attends ton titre")?;
                        let prompt =
                            Notification::new("Écris le titre", "Avec l'année si possible");
                        client.ask_text(&prompt, HOSTNAME, "Matrix 1999")?;
                    }
                }
                Answer::Text { text, .. } if writing => chosen = Some(text),
                _ => println!("  (not about this question)"),
            }
        }
    }
    if let Some(title) = chosen {
        client.close(id, &format!("✅ C'est noté : {title}"))?;
    }
    // Confirms the last answers, so that they are not received again next time.
    client.answers(offset, Duration::ZERO)?;
    println!("question closed");
    Ok(())
}
