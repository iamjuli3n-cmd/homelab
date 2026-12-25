//! File films and series into a Jellyfin library, under names Jellyfin recognises.

mod decide;
mod error;
mod inbox;
mod layout;
mod mover;
mod name;
mod tmdb;

pub use decide::{Decision, decide};
pub use error::Error;
pub use inbox::{Item, Refusal, list};
pub use layout::{episode_path, film_path, subtitle_kind, subtitle_path};
pub use mover::{move_file, set_aside};
pub use name::{Episodes, ParsedName, normalise, parse_episode, parse_film};
pub use tmdb::{Candidate, DEFAULT_API_BASE, ENV_TOKEN, Kind, TmdbClient};
