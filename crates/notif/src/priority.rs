use std::fmt;
use std::str::FromStr;

/// How urgent a notification is. Ordered: `Info < Warning < Critical`.
// Copy: a Priority is a tiny value, so it is copied instead of moved (like an int in Java).
// PartialOrd/Ord: derived from the declaration order of the variants below.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Priority {
    /// Routine information, delivered silently.
    #[default] // value returned by Priority::default()
    Info,
    /// Something needs attention soon.
    Warning,
    /// Something is broken or about to be.
    Critical,
}

impl Priority {
    /// Emoji shown in front of the notification text.
    // `self` by value is free here because Priority is Copy.
    // `&'static str`: a string literal baked into the binary, valid for the whole program.
    pub fn marker(self) -> &'static str {
        // `match` must cover every variant: adding a variant later won't compile until handled here.
        match self {
            Priority::Info => "ℹ️",
            Priority::Warning => "⚠️",
            Priority::Critical => "🚨",
        }
    }
}

// Display is Rust's `toString()`: implementing it also gives `.to_string()` for free.
impl fmt::Display for Priority {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Priority::Info => "info",
            Priority::Warning => "warning",
            Priority::Critical => "critical",
        };
        f.write_str(name)
    }
}

// FromStr enables `"warning".parse::<Priority>()`, and clap will use it to parse `--priority`.
impl FromStr for Priority {
    type Err = ParsePriorityError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        // Case-insensitive, but no trimming: " info" is rejected on purpose.
        match s.to_ascii_lowercase().as_str() {
            "info" => Ok(Priority::Info),
            "warning" => Ok(Priority::Warning),
            "critical" => Ok(Priority::Critical),
            // `to_owned()` copies the borrowed &str into an owned String the error can keep.
            _ => Err(ParsePriorityError {
                input: s.to_owned(),
            }),
        }
    }
}

/// Returned when a string is not a known priority.
// thiserror generates the Display and std::error::Error impls from the #[error] attribute.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown priority `{input}` (expected: info, warning, critical)")]
pub struct ParsePriorityError {
    // Private field: callers read the message, they can't build or alter the error.
    input: String,
}

#[cfg(test)] // compiled only for `cargo test`
mod tests {
    use super::*; // bring the parent module's items into scope

    #[test]
    fn default_is_info() {
        assert_eq!(Priority::default(), Priority::Info);
    }

    #[test]
    fn priorities_are_ordered() {
        assert!(Priority::Info < Priority::Warning);
        assert!(Priority::Warning < Priority::Critical);
    }

    #[test]
    fn parses_lowercase() {
        assert_eq!("warning".parse::<Priority>(), Ok(Priority::Warning));
    }

    #[test]
    fn parses_uppercase() {
        assert_eq!("CRITICAL".parse::<Priority>(), Ok(Priority::Critical));
    }

    #[test]
    fn parses_mixed_case() {
        assert_eq!("Info".parse::<Priority>(), Ok(Priority::Info));
    }

    #[test]
    fn rejects_unknown_value_with_explicit_message() {
        let err = "urgent".parse::<Priority>().unwrap_err();
        assert_eq!(
            err.to_string(),
            "unknown priority `urgent` (expected: info, warning, critical)"
        );
    }

    #[test]
    fn rejects_empty_string() {
        assert!("".parse::<Priority>().is_err());
    }

    #[test]
    fn does_not_trim_input() {
        assert!(" info".parse::<Priority>().is_err());
    }

    #[test]
    fn displays_lowercase_name() {
        assert_eq!(Priority::Warning.to_string(), "warning");
    }

    #[test]
    fn display_and_parse_round_trip() {
        for p in [Priority::Info, Priority::Warning, Priority::Critical] {
            assert_eq!(p.to_string().parse::<Priority>(), Ok(p));
        }
    }

    #[test]
    fn markers_match_priorities() {
        assert_eq!(Priority::Info.marker(), "ℹ️");
        assert_eq!(Priority::Warning.marker(), "⚠️");
        assert_eq!(Priority::Critical.marker(), "🚨");
    }
}
