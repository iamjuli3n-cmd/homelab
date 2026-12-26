/// Errors returned by this crate.
// One enum for the whole crate: callers `match` on the variant to know what went wrong.
// Every reqwest::Error stored here must have gone through `.without_url()`:
// the request URL contains the bot token.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The HTTP client could not be created (TLS backend initialisation).
    #[error("could not create the http client")]
    HttpClient(#[source] reqwest::Error), // #[source]: the cause stays reachable via Error::source()

    /// The request did not get an HTTP answer (DNS, connection, timeout...).
    #[error("request to telegram failed")]
    Request(#[source] reqwest::Error),

    /// Telegram answered with a non-success status.
    #[error("telegram rejected the message (http {status}): {description}")]
    Rejected {
        /// HTTP status code, e.g. 401.
        status: u16,
        /// Telegram's explanation, e.g. "Unauthorized".
        description: String,
    },

    /// Telegram answered with something unexpected.
    #[error("telegram sent an unexpected answer")]
    InvalidAnswer,

    /// The data of a button must be 1 to 64 bytes long. Holds the label of the button.
    #[error("the data of the button `{0}` must be 1 to 64 bytes long")]
    InvalidChoice(String),

    /// A required setting is absent or empty.
    // &'static str: always one of the ENV_* constants, so no allocation is needed.
    #[error("environment variable `{0}` is missing or empty")]
    MissingSetting(&'static str),
}
