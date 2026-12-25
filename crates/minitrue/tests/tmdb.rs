//! Searches against a mock server: no real request is ever sent.

use std::error::Error as _;
use std::sync::{Mutex, MutexGuard, PoisonError};

use minitrue::{Candidate, Error, Kind, TmdbClient};
use mockito::{Server, ServerGuard};

const TOKEN: &str = "secret-token";

/// One request at a time. On a Windows machine with an antivirus, eight or more HTTP clients
/// working at the same moment all time out. The program itself only ever uses one.
fn lock() -> MutexGuard<'static, ()> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner)
}

fn client(server: &ServerGuard) -> TmdbClient {
    TmdbClient::new(TOKEN).unwrap().with_api_base(server.url())
}

/// Serves `body` for this exact path and query, and returns the results of the search.
fn search(
    path: &str,
    body: &str,
    kind: Kind,
    title: &str,
    year: Option<u16>,
) -> Result<Vec<Candidate>, Error> {
    let _guard = lock();
    let mut server = Server::new();
    let mock = server
        .mock("GET", path)
        .match_header("authorization", "Bearer secret-token")
        .with_body(body)
        .create();
    let result = client(&server).search(kind, title, year);
    mock.assert(); // the expected request was received, exactly once
    result
}

/// The error message and all its causes.
fn full_text(err: &Error) -> String {
    let mut text = format!("{err} {err:?}");
    let mut source = err.source();
    while let Some(cause) = source {
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

#[test]
fn film_with_a_year() {
    let results = search(
        "/3/search/movie?query=the+matrix&language=fr-FR&year=1999",
        r#"{ "page": 1, "results": [
            { "id": 603, "title": "Matrix", "original_title": "The Matrix",
              "release_date": "1999-03-31", "popularity": 80.5 },
            { "id": 604, "title": "Matrix Reloaded", "original_title": "The Matrix Reloaded",
              "release_date": "2003-05-15" }
        ] }"#,
        Kind::Film,
        "the matrix",
        Some(1999),
    )
    .unwrap();
    assert_eq!(results.len(), 2);
    assert_eq!(
        results[0],
        Candidate {
            id: 603,
            title: "Matrix".to_owned(),
            original_title: "The Matrix".to_owned(),
            year: Some(1999),
        }
    );
    assert_eq!(results[1].id, 604); // same order as TMDB
}

#[test]
fn series_with_a_year() {
    let results = search(
        "/3/search/tv?query=dark&language=fr-FR&first_air_date_year=2017",
        r#"{ "results": [{ "id": 70523, "name": "Dark", "original_name": "Dark (de)",
                           "first_air_date": "2017-12-01" }] }"#,
        Kind::Series,
        "dark",
        Some(2017),
    )
    .unwrap();
    assert_eq!(
        results,
        [Candidate {
            id: 70523,
            title: "Dark".to_owned(),
            original_title: "Dark (de)".to_owned(),
            year: Some(2017),
        }]
    );
}

#[test]
fn year_is_not_sent_when_unknown() {
    let path = "/3/search/movie?query=matrix&language=fr-FR";
    let results = search(path, r#"{ "results": [] }"#, Kind::Film, "matrix", None);
    assert_eq!(results.unwrap(), []);
}

#[test]
fn title_is_encoded() {
    let path = "/3/search/movie?query=Astérix+%26+Obélix&language=fr-FR".replace('é', "%C3%A9");
    let body = r#"{ "results": [] }"#;
    let results = search(&path, body, Kind::Film, "Astérix & Obélix", None);
    assert_eq!(results.unwrap(), []);
}

#[test]
fn unusable_dates_give_no_year() {
    let results = search(
        "/3/search/movie?query=x&language=fr-FR",
        r#"{ "results": [
            { "id": 1, "title": "a", "original_title": "a", "release_date": "" },
            { "id": 2, "title": "b", "original_title": "b", "release_date": null },
            { "id": 3, "title": "c", "original_title": "c" }
        ] }"#,
        Kind::Film,
        "x",
        None,
    )
    .unwrap();
    assert!(results.iter().all(|candidate| candidate.year.is_none()));
    assert_eq!(results.len(), 3);
}

#[test]
fn rejected_search_keeps_the_explanation() {
    let _guard = lock();
    let mut server = Server::new();
    server
        .mock("GET", mockito::Matcher::Any)
        .with_status(401)
        .with_body(r#"{ "status_code": 7, "status_message": "Invalid API key" }"#)
        .create();
    let err = client(&server).search(Kind::Film, "x", None).unwrap_err();
    assert_eq!(
        err.to_string(),
        "tmdb rejected the search (http 401): Invalid API key"
    );
    assert!(!full_text(&err).contains(TOKEN));
}

#[test]
fn rejected_search_without_json_keeps_the_body() {
    let _guard = lock();
    let mut server = Server::new();
    server
        .mock("GET", mockito::Matcher::Any)
        .with_status(502)
        .with_body("Bad Gateway")
        .create();
    let err = client(&server).search(Kind::Film, "x", None).unwrap_err();
    assert_eq!(
        err.to_string(),
        "tmdb rejected the search (http 502): Bad Gateway"
    );
}

#[test]
fn unexpected_answers_are_errors() {
    // An error, not "no result": the caller must not ask the user about a TMDB problem.
    for body in ["not json", "{}"] {
        let path = "/3/search/movie?query=x&language=fr-FR";
        let err = search(path, body, Kind::Film, "x", None).unwrap_err();
        assert!(matches!(err, Error::InvalidAnswer(_)));
    }
}

#[test]
fn unreachable_server_never_leaks_the_token() {
    let _guard = lock();
    let client = TmdbClient::new(TOKEN)
        .unwrap()
        .with_api_base("http://127.0.0.1:1");
    let err = client.search(Kind::Film, "x", None).unwrap_err();
    assert!(matches!(err, Error::Request(_)));
    assert!(!full_text(&err).contains(TOKEN));
}
