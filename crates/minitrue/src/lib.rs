//! File films and series into a Jellyfin library, under names Jellyfin recognises.

mod name;

pub use name::{Episodes, ParsedName, normalise, parse_episode, parse_film};
