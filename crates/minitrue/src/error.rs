use std::io;
use std::path::PathBuf;

/// Errors returned by this crate.
// Every reqwest::Error stored here must have gone through `.without_url()`.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The HTTP client could not be created (TLS backend initialisation).
    #[error("could not create the http client")]
    HttpClient(#[source] reqwest::Error),

    /// The request did not get a complete HTTP answer (DNS, connection, timeout...).
    #[error("request to tmdb failed")]
    Request(#[source] reqwest::Error),

    /// TMDB answered with a non-success status.
    #[error("tmdb rejected the search (http {status}): {message}")]
    Rejected {
        /// HTTP status code, e.g. 401.
        status: u16,
        /// TMDB's explanation, e.g. "Invalid API key".
        message: String,
    },

    /// TMDB answered with something else than a list of results.
    #[error("tmdb sent an unexpected answer")]
    InvalidAnswer(#[source] serde_json::Error),

    /// A required setting is absent or empty.
    #[error("environment variable `{0}` is missing or empty")]
    MissingSetting(&'static str),

    /// Another file already has this name. Nothing was changed.
    #[error("`{}` already exists", .0.display())]
    AlreadyExists(PathBuf),

    /// The file system refused a move.
    #[error("could not move `{}`", path.display())]
    Move {
        /// File or folder that was being moved.
        path: PathBuf,
        /// Explanation of the system.
        source: io::Error,
    },
}
