use std::fmt;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::Error;

/// Base URL of the TMDB API.
pub const DEFAULT_API_BASE: &str = "https://api.themoviedb.org";
/// Environment variable holding the "API Read Access Token" of TMDB.
pub const ENV_TOKEN: &str = "TMDB_TOKEN";

const TIMEOUT: Duration = Duration::from_secs(15);

/// What is searched for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    /// A film.
    Film,
    /// A series.
    Series,
}

/// A film or a series that may be the right one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
    /// Number of the title on TMDB.
    pub id: u64,
    /// French title, or the original one when there is no translation.
    pub title: String,
    /// Title in the original language.
    pub original_title: String,
    /// Year of release, or of the first episode.
    pub year: Option<u16>,
}

#[derive(Deserialize)]
struct RawPage {
    results: Vec<RawResult>,
}

// `alias`: films and series use different names for the same information.
#[derive(Deserialize)]
struct RawResult {
    id: u64,
    #[serde(alias = "name")]
    title: String,
    #[serde(alias = "original_name")]
    original_title: String,
    #[serde(alias = "first_air_date")]
    release_date: Option<String>,
}

// From: enables `.map(Candidate::from)`, and keeps the raw format out of the rest of the code.
impl From<RawResult> for Candidate {
    fn from(raw: RawResult) -> Self {
        Self {
            id: raw.id,
            title: raw.title,
            original_title: raw.original_title,
            // "1999-03-31": get(..4) gives None instead of a crash when the text is too short.
            year: raw
                .release_date
                .and_then(|date| date.get(..4)?.parse().ok()),
        }
    }
}

/// Searches titles on TMDB.
// No derived Debug: it would print the token.
pub struct TmdbClient {
    http: reqwest::blocking::Client,
    api_base: String,
    token: String,
}

impl TmdbClient {
    /// Builds a client for the official API, with a 15 second timeout.
    pub fn new(token: impl Into<String>) -> Result<Self, Error> {
        let http = reqwest::blocking::Client::builder()
            .timeout(TIMEOUT)
            .build()
            .map_err(|err| Error::HttpClient(err.without_url()))?;
        Ok(Self {
            http,
            api_base: DEFAULT_API_BASE.to_owned(),
            token: token.into(),
        })
    }

    /// Builds a client from `TMDB_TOKEN`.
    pub fn from_env() -> Result<Self, Error> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    /// Builds a client from any key → value source, so tests never touch the real environment.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, Error> {
        let token = lookup(ENV_TOKEN)
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
            .ok_or(Error::MissingSetting(ENV_TOKEN))?;
        Self::new(token)
    }

    /// Uses another API base URL (used by tests to target a mock server).
    /// A trailing `/` is removed.
    pub fn with_api_base(mut self, api_base: impl Into<String>) -> Self {
        let api_base: String = api_base.into();
        self.api_base = api_base.trim_end_matches('/').to_owned();
        self
    }

    /// Searches a title. Returns the first page of results, in the order of TMDB.
    pub fn search(
        &self,
        kind: Kind,
        title: &str,
        year: Option<u16>,
    ) -> Result<Vec<Candidate>, Error> {
        let (path, year_parameter) = match kind {
            Kind::Film => ("movie", "year"),
            Kind::Series => ("tv", "first_air_date_year"),
        };
        let mut request = self
            .http
            .get(format!("{}/3/search/{path}", self.api_base))
            .bearer_auth(&self.token) // in a header: the token never appears in the URL
            .query(&[("query", title), ("language", "fr-FR")]); // encodes spaces, accents and &
        if let Some(year) = year {
            request = request.query(&[(year_parameter, year)]);
        }

        let response = request
            .send()
            .map_err(|err| Error::Request(err.without_url()))?;
        let status = response.status();
        let body = response
            .text()
            .map_err(|err| Error::Request(err.without_url()))?;
        if !status.is_success() {
            return Err(Error::Rejected {
                status: status.as_u16(),
                message: status_message(body),
            });
        }

        let page: RawPage = serde_json::from_str(&body).map_err(Error::InvalidAnswer)?;
        Ok(page.results.into_iter().map(Candidate::from).collect())
    }
}

/// TMDB errors look like `{"status_code":7,"status_message":"Invalid API key"}`.
/// Returns that message, or the raw body if it is something else.
fn status_message(body: String) -> String {
    #[derive(Deserialize)]
    struct RawError {
        status_message: String,
    }
    match serde_json::from_str::<RawError>(&body) {
        Ok(error) => error.status_message,
        Err(_) => body,
    }
}

impl fmt::Debug for TmdbClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TmdbClient")
            .field("api_base", &self.api_base)
            .field("token", &"***")
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_is_required() {
        for value in [None, Some(""), Some("  \n")] {
            let err = TmdbClient::from_lookup(|_| value.map(str::to_owned)).unwrap_err();
            assert!(matches!(err, Error::MissingSetting("TMDB_TOKEN")));
        }
    }

    #[test]
    fn token_is_read_from_its_variable_and_trimmed() {
        let client = TmdbClient::from_lookup(|name| {
            (name == "TMDB_TOKEN").then(|| " secret-token\n".to_owned())
        });
        assert_eq!(client.unwrap().token, "secret-token");
    }

    #[test]
    fn official_api_is_the_default() {
        let client = TmdbClient::new("t").unwrap();
        assert_eq!(client.api_base, "https://api.themoviedb.org");
        let client = client.with_api_base("http://localhost/");
        assert_eq!(client.api_base, "http://localhost");
    }

    #[test]
    fn debug_never_shows_the_token() {
        let text = format!("{:?}", TmdbClient::new("secret-token").unwrap());
        assert!(text.contains("api_base"));
        assert!(!text.contains("secret-token"));
    }
}
