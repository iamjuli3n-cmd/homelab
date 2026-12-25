//! File films and series into a Jellyfin library, under names Jellyfin recognises.

mod error;
mod name;
mod tmdb;

pub use error::Error;
pub use name::{Episodes, ParsedName, normalise, parse_episode, parse_film};
pub use tmdb::{Candidate, DEFAULT_API_BASE, ENV_TOKEN, Kind, TmdbClient};
