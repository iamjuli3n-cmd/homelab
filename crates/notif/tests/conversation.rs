//! Questions and answers, against a local mock server.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use mockito::{Matcher, Mock, Server, ServerGuard};
use notif::{Answer, Choice, Error, Notification, Priority, TelegramClient};
use serde_json::{Value, json};

const TOKEN: &str = "TEST_TOKEN";

/// One test at a time. On a Windows machine with an antivirus, eight or more HTTP clients
/// working at the same moment all time out.
fn lock() -> MutexGuard<'static, ()> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner)
}

fn client(server: &ServerGuard) -> TelegramClient {
    TelegramClient::new(TOKEN, "42")
        .unwrap()
        .with_api_base(server.url())
}

fn mock(server: &mut ServerGuard, method: &str, body: Matcher, result: &Value) -> Mock {
    server
        .mock("POST", format!("/botTEST_TOKEN/{method}").as_str())
        .match_body(body)
        .with_body(json!({ "ok": true, "result": result }).to_string())
        .create()
}

fn choice(label: &str, data: &str) -> Choice {
    Choice {
        label: label.to_owned(),
        data: data.to_owned(),
    }
}

fn question() -> Notification {
    Notification::new("Quel est ce film ?", "matrix").with_priority(Priority::Warning)
}

/// Gives these updates to `answers`, with an offset of 5.
fn read(updates: Value) -> (i64, Vec<Answer>) {
    let mut server = Server::new();
    mock(&mut server, "getUpdates", Matcher::Any, &updates);
    client(&server).answers(5, Duration::ZERO).unwrap()
}

fn press(chat: i64) -> Value {
    json!([{ "update_id": 10, "callback_query": {
        "id": "abc", "data": "1:0", "message": { "message_id": 7, "chat": { "id": chat } }
    } }])
}

fn pressed() -> Answer {
    Answer::Choice {
        message_id: 7,
        data: "1:0".to_owned(),
    }
}

#[test]
fn question_is_sent_with_one_button_per_line() {
    let _guard = lock();
    let mut server = Server::new();
    let expected = json!({
        "chat_id": "42",
        "text": "⚠️ [tower] Quel est ce film ?\n\nmatrix",
        "disable_notification": false,
        "reply_markup": { "inline_keyboard": [
            [{ "text": "Matrix (1999)", "callback_data": "1:0" }],
            [{ "text": "Aucun", "callback_data": "1:none" }],
        ] },
    });
    let sent = mock(
        &mut server,
        "sendMessage",
        Matcher::Json(expected),
        &json!({ "message_id": 7 }),
    );
    let choices = [choice("Matrix (1999)", "1:0"), choice("Aucun", "1:none")];
    let id = client(&server).ask(&question(), "tower", &choices);
    sent.assert();
    assert_eq!(id.unwrap(), 7);
}

#[test]
fn data_is_1_to_64_bytes() {
    let _guard = lock();
    let mut server = Server::new();
    let sent = mock(
        &mut server,
        "sendMessage",
        Matcher::Any,
        &json!({ "message_id": 7 }),
    );
    let ask = |data: &str| client(&server).ask(&question(), "tower", &[choice("A", data)]);

    assert!(ask("x").is_ok());
    assert!(ask(&"x".repeat(64)).is_ok());
    // 33 characters, but 66 bytes.
    for data in ["", &"x".repeat(65), &"é".repeat(33)] {
        assert!(matches!(ask(data), Err(Error::InvalidChoice(label)) if label == "A"));
    }
    sent.expect(2).assert(); // nothing was sent for the invalid ones
}

#[test]
fn question_without_message_id_is_an_invalid_answer() {
    let _guard = lock();
    let mut server = Server::new();
    mock(&mut server, "sendMessage", Matcher::Any, &json!({}));
    let result = client(&server).ask(&question(), "tower", &[]);
    assert!(matches!(result, Err(Error::InvalidAnswer)));
}

#[test]
fn button_press_is_returned_and_acknowledged() {
    let _guard = lock();
    let mut server = Server::new();
    let expected = json!({
        "offset": 5,
        "timeout": 1,
        "allowed_updates": ["message", "callback_query"],
    });
    let read = mock(
        &mut server,
        "getUpdates",
        Matcher::Json(expected),
        &press(42),
    );
    let acknowledged = mock(
        &mut server,
        "answerCallbackQuery",
        Matcher::Json(json!({ "callback_query_id": "abc" })),
        &json!(true),
    );
    let result = client(&server).answers(5, Duration::from_secs(1)).unwrap();
    read.assert();
    acknowledged.assert();
    assert_eq!(result, (11, vec![pressed()]));
}

#[test]
fn failed_acknowledgement_keeps_the_answer() {
    let _guard = lock();
    // read() does not serve answerCallbackQuery: the mock server answers with an error.
    assert_eq!(read(press(42)), (11, vec![pressed()]));
}

#[test]
fn texts_with_and_without_reply() {
    let _guard = lock();
    let (next, answers) = read(json!([
        { "update_id": 10, "message": {
            "message_id": 8, "chat": { "id": 42 }, "text": "Matrix 1999",
            "reply_to_message": { "message_id": 7 } } },
        { "update_id": 11, "message": {
            "message_id": 9, "chat": { "id": 42 }, "text": "bonjour" } },
    ]));
    assert_eq!(next, 12);
    assert_eq!(
        answers,
        [
            Answer::Text {
                in_reply_to: Some(7),
                text: "Matrix 1999".to_owned()
            },
            Answer::Text {
                in_reply_to: None,
                text: "bonjour".to_owned()
            },
        ]
    );
}

#[test]
fn other_chats_are_ignored_but_counted() {
    let _guard = lock();
    assert_eq!(read(press(43)), (11, vec![]));
    let text = json!([{ "update_id": 10, "message": {
        "message_id": 8, "chat": { "id": -42 }, "text": "Matrix 1999" } }]);
    assert_eq!(read(text), (11, vec![]));
}

#[test]
fn other_chats_are_not_acknowledged() {
    let _guard = lock();
    let mut server = Server::new();
    mock(&mut server, "getUpdates", Matcher::Any, &press(43));
    let acknowledged = mock(
        &mut server,
        "answerCallbackQuery",
        Matcher::Any,
        &json!(true),
    );
    client(&server).answers(5, Duration::ZERO).unwrap();
    acknowledged.expect(0).assert();
}

#[test]
fn nothing_new_keeps_the_offset() {
    let _guard = lock();
    assert_eq!(read(json!([])), (5, vec![]));
}

#[test]
fn unusable_updates_are_skipped_but_counted() {
    let _guard = lock();
    let updates = json!([
        // The highest number is not always the last one.
        { "update_id": 13, "message": { "chat": { "id": 42 }, "photo": [] } },
        { "update_id": 10, "something_new": {} },
        { "update_id": 11, "callback_query": { "id": "abc" } },
        { "update_id": 12, "message": "not an object" },
    ]);
    assert_eq!(read(updates), (14, vec![]));
}

#[test]
fn second_reader_is_rejected() {
    let _guard = lock();
    let mut server = Server::new();
    server
        .mock("POST", "/botTEST_TOKEN/getUpdates")
        .with_status(409)
        .with_body(r#"{"ok":false,"error_code":409,"description":"Conflict"}"#)
        .create();
    let result = client(&server).answers(0, Duration::ZERO);
    assert!(matches!(
        result,
        Err(Error::Rejected { status: 409, description }) if description == "Conflict"
    ));
}

#[test]
fn unexpected_answers_are_errors() {
    let _guard = lock();
    for body in ["not json", "{}", r#"{"ok":true,"result":{}}"#] {
        let mut server = Server::new();
        server
            .mock("POST", "/botTEST_TOKEN/getUpdates")
            .with_body(body)
            .create();
        let result = client(&server).answers(0, Duration::ZERO);
        assert!(matches!(result, Err(Error::InvalidAnswer)), "{body}");
    }
}

#[test]
fn close_replaces_the_text_and_removes_the_buttons() {
    let _guard = lock();
    let mut server = Server::new();
    let expected = json!({
        "chat_id": "42",
        "message_id": 7,
        "text": "✅ Matrix (1999)",
        "reply_markup": { "inline_keyboard": [] },
    });
    let edited = mock(
        &mut server,
        "editMessageText",
        Matcher::Json(expected),
        &json!({}),
    );
    client(&server).close(7, "✅ Matrix (1999)").unwrap();
    edited.assert();
}

/// Closes a question; Telegram refuses with this description.
fn close_refused(description: &str) -> Result<(), Error> {
    let mut server = Server::new();
    server
        .mock("POST", "/botTEST_TOKEN/editMessageText")
        .with_status(400)
        .with_body(json!({ "ok": false, "description": description }).to_string())
        .create();
    client(&server).close(7, "x")
}

#[test]
fn closing_twice_is_harmless() {
    let _guard = lock();
    let same = "Bad Request: message is not modified: specified new message content is the same";
    assert!(close_refused(same).is_ok());
    let absent = close_refused("Bad Request: message to edit not found");
    assert!(matches!(absent, Err(Error::Rejected { status: 400, .. })));
}

#[test]
fn text_question_opens_the_reply_field() {
    let _guard = lock();
    let mut server = Server::new();
    let expected = json!({
        "chat_id": "42",
        "text": "⚠️ [tower] Quel est ce film ?\n\nmatrix",
        "disable_notification": false,
        "reply_markup": { "force_reply": true, "input_field_placeholder": "Matrix 1999" },
    });
    let sent = mock(
        &mut server,
        "sendMessage",
        Matcher::Json(expected),
        &json!({ "message_id": 8 }),
    );
    let id = client(&server).ask_text(&question(), "tower", "Matrix 1999");
    sent.assert();
    assert_eq!(id.unwrap(), 8);
}

#[test]
fn errors_never_leak_the_token() {
    let _guard = lock();
    let client = TelegramClient::new(TOKEN, "42")
        .unwrap()
        .with_api_base("http://127.0.0.1:1");
    for err in [
        client.ask(&question(), "tower", &[]).unwrap_err(),
        client.ask_text(&question(), "tower", "x").unwrap_err(),
        client.answers(0, Duration::ZERO).unwrap_err(),
        client.close(7, "x").unwrap_err(),
    ] {
        assert!(matches!(err, Error::Request(_)));
        assert!(!format!("{err} {err:?}").contains(TOKEN));
    }
}
