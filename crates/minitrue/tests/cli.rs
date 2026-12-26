//! Runs the real `minitrue` program against mock servers. Nothing leaves the machine.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use mockito::{Matcher, Server, ServerGuard};
use serde_json::{Value, json};
use tempfile::TempDir;

/// One test at a time, see tests/tmdb.rs.
fn lock() -> MutexGuard<'static, ()> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A media folder with one film in `ready`, and a server that plays TMDB and Telegram.
struct Setup {
    dir: TempDir,
    server: ServerGuard,
}

impl Setup {
    fn new(tmdb_status: usize) -> Self {
        let dir = tempfile::tempdir().unwrap();
        for folder in ["films", "series"] {
            fs::create_dir_all(dir.path().join("import/ready").join(folder)).unwrap();
        }
        let mut server = Server::new();
        let results = json!({ "results": [{ "id": 603, "title": "Matrix",
            "original_title": "The Matrix", "release_date": "1999-03-31" }] });
        server
            .mock("GET", "/3/search/movie")
            .match_query(Matcher::Any)
            .with_status(tmdb_status)
            .with_body(results.to_string())
            .create();
        let setup = Self { dir, server };
        fs::write(setup.ready(), "film").unwrap();
        setup
    }

    fn ready(&self) -> PathBuf {
        self.dir.path().join("import/ready/films/Matrix.1999.mkv")
    }

    fn filed(&self) -> PathBuf {
        self.dir
            .path()
            .join("library/films/Matrix (1999) [tmdbid-603]/Matrix (1999) [tmdbid-603].mkv")
    }

    fn state(&self) -> PathBuf {
        self.dir.path().join("state.json")
    }

    /// `minitrue import` on this folder, with fake tokens.
    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_minitrue"));
        command
            .arg("import")
            .arg("--media")
            .arg(self.dir.path())
            .arg("--state")
            .arg(self.state())
            .args(["--tmdb-api", &self.server.url()])
            .args(["--telegram-api", &self.server.url()])
            .env("TMDB_TOKEN", "tmdb-secret")
            .env("TELEGRAM_BOT_TOKEN", "bot-secret")
            .env("TELEGRAM_CHAT_ID", "42");
        command
    }
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn simulation_prints_the_move_and_changes_nothing() {
    let _guard = lock();
    let setup = Setup::new(200);
    // Telegram is not needed for a simulation.
    let output = setup
        .command()
        .env_remove("TELEGRAM_BOT_TOKEN")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("Matrix.1999.mkv -> "), "{text}");
    assert!(text.contains("[tmdbid-603].mkv"), "{text}");
    assert!(setup.ready().exists());
    assert!(!setup.filed().exists());
    assert!(!setup.state().exists());
}

#[test]
fn apply_moves_the_film_and_sends_a_message() {
    let _guard = lock();
    let mut setup = Setup::new(200);
    let sent = setup
        .server
        .mock("POST", "/botbot-secret/sendMessage")
        .match_body(Matcher::Regex("Film ajouté.*Matrix \\(1999\\)".to_owned()))
        .with_body("{}")
        .create();
    let output = setup.command().arg("--apply").output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    sent.assert();
    assert!(!setup.ready().exists());
    assert_eq!(fs::read_to_string(setup.filed()).unwrap(), "film");

    let state: Value = serde_json::from_str(&fs::read_to_string(setup.state()).unwrap()).unwrap();
    let date = state["imported"][0]["date"].as_u64().unwrap();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    assert!(now.as_secs() - date < 60);
}

#[test]
fn unsent_message_is_only_a_warning() {
    let _guard = lock();
    // The mock server does not know sendMessage: it answers with an error.
    let setup = Setup::new(200);
    let output = setup.command().arg("--apply").output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert!(stderr(&output).contains("warning: message not sent"));
    assert!(!stderr(&output).contains("secret"));
    assert!(setup.filed().exists());
}

#[test]
fn tmdb_failure_exits_with_1_and_keeps_the_file() {
    let _guard = lock();
    let setup = Setup::new(500);
    let output = setup.command().arg("--apply").output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("Matrix.1999.mkv: tmdb rejected the search (http 500)"));
    assert!(!stderr(&output).contains("secret"));
    assert!(setup.ready().exists());
}

/// The film gets a name that TMDB does not confirm, and Telegram accepts everything.
fn doubtful() -> Setup {
    let mut setup = Setup::new(200);
    fs::rename(setup.ready(), setup.ready().with_file_name("other.mkv")).unwrap();
    let answers = [
        ("sendMessage", json!({ "message_id": 7 })),
        ("answerCallbackQuery", json!(true)),
        ("editMessageText", json!({})),
    ];
    for (method, result) in answers {
        setup
            .server
            .mock("POST", format!("/botbot-secret/{method}").as_str())
            .with_body(json!({ "ok": true, "result": result }).to_string())
            .create();
    }
    setup
}

/// Telegram gives this list of updates at every call.
fn updates(setup: &mut Setup, updates: Value) {
    setup
        .server
        .mock("POST", "/botbot-secret/getUpdates")
        .with_body(json!({ "ok": true, "result": updates }).to_string())
        .create();
}

#[test]
fn doubtful_film_is_filed_once_answered() {
    let _guard = lock();
    let mut setup = doubtful();
    let press = json!([{ "update_id": 1, "callback_query": { "id": "a", "data": "0:0",
        "message": { "message_id": 7, "chat": { "id": 42 } } } }]);
    updates(&mut setup, press);
    let output = setup.command().arg("--apply").output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stderr(&output), "");
    assert!(setup.filed().exists());
}

#[test]
fn title_can_be_written_by_hand() {
    let _guard = lock();
    let mut setup = doubtful();
    let chat = json!({ "id": 42 });
    let write_then_type = json!([
        { "update_id": 1, "callback_query": { "id": "a", "data": "0:write",
            "message": { "message_id": 7, "chat": chat } } },
        { "update_id": 2, "message": { "message_id": 9, "chat": chat, "text": "Matrix 1999",
            "reply_to_message": { "message_id": 8 } } },
    ]);
    updates(&mut setup, write_then_type);
    // The most recent mock that matches wins over the ones of doubtful().
    let field = setup
        .server
        .mock("POST", "/botbot-secret/sendMessage")
        .match_body(Matcher::Regex("force_reply".to_owned()))
        .with_body(json!({ "ok": true, "result": { "message_id": 8 } }).to_string())
        .create();
    let closed = setup
        .server
        .mock("POST", "/botbot-secret/editMessageText")
        .match_body(Matcher::Regex("C'est noté : Matrix \\(1999\\)".to_owned()))
        .with_body("{}")
        .create();
    let output = setup.command().arg("--apply").output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    field.assert();
    closed.assert();
    assert!(setup.filed().exists());
}

#[test]
fn no_wait_leaves_the_question_open() {
    let _guard = lock();
    let mut setup = doubtful();
    updates(&mut setup, json!([]));
    let output = setup
        .command()
        .args(["--apply", "--no-wait"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(setup.dir.path().join("import/pending/other.mkv").exists());
    let state: Value = serde_json::from_str(&fs::read_to_string(setup.state()).unwrap()).unwrap();
    assert_eq!(state["pending"]["0"]["message_id"], 7);
}

#[test]
fn missing_settings_are_named_before_any_move() {
    let _guard = lock();
    let setup = Setup::new(200);
    for name in ["TMDB_TOKEN", "TELEGRAM_BOT_TOKEN", "TELEGRAM_CHAT_ID"] {
        let output = setup
            .command()
            .arg("--apply")
            .env_remove(name)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(stderr(&output).contains(name));
        assert!(setup.ready().exists());
    }
}
