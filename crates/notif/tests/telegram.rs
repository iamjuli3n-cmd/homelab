//! Integration tests of the HTTP layer, against a local mock server instead of api.telegram.org.
// Files in tests/ are compiled as a separate crate: only the public API of `notif` is visible.

use mockito::{Matcher, Mock, Server, ServerGuard};
use notif::{Error, Notification, Priority, TelegramClient};
use serde_json::json;

const TOKEN: &str = "TEST_TOKEN";
const OK_BODY: &str = r#"{"ok":true,"result":{}}"#; // r#""#: raw string, quotes need no escaping

fn client(api_base: &str) -> TelegramClient {
    TelegramClient::new(TOKEN, "42")
        .unwrap()
        .with_api_base(api_base)
}

/// Mock of `sendMessage` answering with `status` and `answer`, only if the request body matches.
// The server is stopped when its ServerGuard goes out of scope, at the end of each test.
fn mock_send(server: &mut ServerGuard, body: Matcher, status: usize, answer: &str) -> Mock {
    server
        .mock("POST", "/botTEST_TOKEN/sendMessage")
        .match_header("content-type", "application/json")
        .match_body(body)
        .with_status(status)
        .with_body(answer)
        .create()
}

/// Sends to a port where nothing listens, and returns the resulting error.
fn unreachable_server_error() -> Error {
    client("http://127.0.0.1:1")
        .send(&Notification::new("Disk", "sdb"), "tower")
        .unwrap_err()
}

#[test]
fn warning_is_posted_with_the_exact_body() {
    let mut server = Server::new();
    let expected = json!({
        "chat_id": "42",
        "text": "⚠️ [tower] Disk\n\nsdb",
        "disable_notification": false,
    });
    let mock = mock_send(&mut server, Matcher::Json(expected), 200, OK_BODY);

    let n = Notification::new("Disk", "sdb").with_priority(Priority::Warning);
    let result = client(&server.url()).send(&n, "tower");

    mock.assert(); // the request really happened, exactly once
    assert!(result.is_ok());
}

#[test]
fn info_is_sent_silently() {
    let mut server = Server::new();
    let silent = Matcher::PartialJson(json!({ "disable_notification": true }));
    let mock = mock_send(&mut server, silent, 200, OK_BODY);

    let result = client(&server.url()).send(&Notification::new("Backup", "done"), "tower");

    mock.assert();
    assert!(result.is_ok());
}

#[test]
fn critical_is_sent_with_sound() {
    let mut server = Server::new();
    let ringing = Matcher::PartialJson(json!({ "disable_notification": false }));
    let mock = mock_send(&mut server, ringing, 200, OK_BODY);

    let n = Notification::new("Disk", "dead").with_priority(Priority::Critical);
    let result = client(&server.url()).send(&n, "tower");

    mock.assert();
    assert!(result.is_ok());
}

#[test]
fn api_rejection_carries_status_and_description() {
    let mut server = Server::new();
    let answer = r#"{"ok":false,"error_code":401,"description":"Unauthorized"}"#;
    let mock = mock_send(&mut server, Matcher::Any, 401, answer);

    let result = client(&server.url()).send(&Notification::new("Disk", "sdb"), "tower");

    mock.assert();
    // `if` guard: a String field can't be compared to a literal directly in a pattern.
    assert!(matches!(
        result,
        Err(Error::Rejected { status: 401, description }) if description == "Unauthorized"
    ));
}

#[test]
fn non_json_error_falls_back_to_the_raw_body() {
    let mut server = Server::new();
    let mock = mock_send(&mut server, Matcher::Any, 500, "oops");

    let result = client(&server.url()).send(&Notification::new("Disk", "sdb"), "tower");

    mock.assert();
    assert!(matches!(
        result,
        Err(Error::Rejected { status: 500, description }) if description == "oops"
    ));
}

#[test]
fn unreachable_server_is_a_request_error() {
    assert!(matches!(unreachable_server_error(), Error::Request(_)));
}

#[test]
fn request_error_never_leaks_the_token() {
    let err = unreachable_server_error();
    assert!(!format!("{err}").contains(TOKEN));
    // {:?} also prints the wrapped reqwest error, whose URL would contain the token.
    assert!(!format!("{err:?}").contains(TOKEN));
}
