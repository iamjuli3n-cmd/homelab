use std::fmt;

use serde::{Deserialize, Serialize};

/// Words that never belong to a title: the title ends before them.
const TECHNICAL: &[&str] = &[
    "480p",
    "576p",
    "720p",
    "1080p",
    "2160p",
    "4k",
    "uhd",
    "hdr",
    "bluray",
    "brrip",
    "bdrip",
    "dvdrip",
    "webrip",
    "web-dl",
    "hdtv",
    "x264",
    "x265",
    "h264",
    "h265",
    "hevc",
    "avc",
    "aac",
    "ac3",
    "dts",
    "vff",
    "vfq",
    "vf",
    "vostfr",
    "truefrench",
    "remux",
    "repack",
];

/// Technical words that are also ordinary ones, as in "The French Dispatch":
/// they only end the title when there is no year to do it.
const AMBIGUOUS: &[&str] = &["web", "multi", "french", "proper", "extended", "unrated"];

/// Position of one or several episodes stored in the same file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Episodes {
    /// Season number, 0 for the specials.
    pub season: u16,
    /// First episode of the file.
    pub first: u16,
    /// Last episode of the file, equal to `first` when there is only one.
    pub last: u16,
}

/// `S01E02`, or `S01E01-E02` for several episodes.
impl fmt::Display for Episodes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // {:02}: at least two digits, completed with zeros.
        write!(f, "S{:02}E{:02}", self.season, self.first)?;
        if self.last > self.first {
            write!(f, "-E{:02}", self.last)?;
        }
        Ok(())
    }
}

/// What a file name says about its content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedName {
    /// Title, as written in the file name.
    pub title: String,
    /// Release year.
    pub year: Option<u16>,
    /// Season and episodes, for a series.
    pub episodes: Option<Episodes>,
}

/// Reads the name of a film. `stem`: file or folder name without extension.
pub fn parse_film(stem: &str) -> ParsedName {
    let (title, year) = title_and_year(&words(stem));
    ParsedName {
        title,
        year,
        episodes: None,
    }
}

/// Reads the name of an episode. `episodes` is `None` when no number is found.
pub fn parse_episode(stem: &str) -> ParsedName {
    let words = words(stem);
    // find_map stops at the first word that is an episode, and gives its position with it.
    let found = words
        .iter()
        .enumerate()
        .find_map(|(i, word)| Some((i, episode_word(word)?)));
    let (end, episodes) = match found {
        Some((position, episodes)) => (position, Some(episodes)),
        None => (words.len(), None),
    };
    let (title, year) = title_and_year(&words[..end]);
    ParsedName {
        title,
        year,
        episodes,
    }
}

/// Simplified title, used to compare: `L'Été` and `l.ete` give the same text.
pub fn normalise(title: &str) -> String {
    let mut simple = String::with_capacity(title.len());
    for c in title.chars().flat_map(char::to_lowercase) {
        match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => simple.push('a'),
            'ç' => simple.push('c'),
            'è' | 'é' | 'ê' | 'ë' => simple.push('e'),
            'ì' | 'í' | 'î' | 'ï' => simple.push('i'),
            'ñ' => simple.push('n'),
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' => simple.push('o'),
            'ù' | 'ú' | 'û' | 'ü' => simple.push('u'),
            'ý' | 'ÿ' => simple.push('y'),
            'œ' => simple.push_str("oe"),
            'æ' => simple.push_str("ae"),
            // Accents stored apart from their letter, as macOS does: dropped.
            '\u{300}'..='\u{36f}' => {}
            c if c.is_alphanumeric() => simple.push(c),
            _ => simple.push(' '),
        }
    }
    // Merges the spaces and removes those at both ends.
    simple.split_whitespace().collect::<Vec<_>>().join(" ")
}

// The words borrow the file name: `&str` slices, no text is copied.
fn words(stem: &str) -> Vec<&str> {
    let all = split(stem);
    // "[Group] Title": the group is dropped, unless nothing but a year or technical words follow,
    // because "[REC] 2007" is a film.
    if let Some((_, rest)) = stem
        .strip_prefix('[')
        .and_then(|inner| inner.split_once(']'))
    {
        let rest = split(rest);
        if rest
            .first()
            .is_some_and(|word| year(word).is_none() && !is_in(TECHNICAL, word))
        {
            return rest;
        }
    }
    all
}

fn split(text: &str) -> Vec<&str> {
    text.split(|c: char| c == '.' || c == '_' || c.is_whitespace())
        .filter(|word| !word.is_empty())
        .collect()
}

fn title_and_year(words: &[&str]) -> (String, Option<u16>) {
    // The first word always belongs to the title: "1917" and "Web Therapy" are real titles.
    let first_in = |list| {
        (1..words.len())
            .find(|&i| is_in(list, words[i]))
            .unwrap_or(words.len())
    };
    let end = first_in(TECHNICAL);

    // The last year wins: "Blade Runner 2049 2017".
    let found = (1..end).rev().find_map(|i| Some((i, year(words[i])?)));
    match found {
        Some((position, year)) => (join(&words[..position]), Some(year)),
        None => (join(&words[..end.min(first_in(AMBIGUOUS))]), None),
    }
}

fn join(words: &[&str]) -> String {
    let title = words.join(" ");
    // "Breaking Bad - S01E02" leaves a dash at the end.
    title.trim_matches([' ', '-']).to_owned()
}

/// `1999` or `(1999)`.
fn year(word: &str) -> Option<u16> {
    let digits = without_brackets(word);
    if digits.len() != 4 {
        return None; // parse() would accept "+199"
    }
    let year = digits.parse().ok()?;
    (1900..=2099).contains(&year).then_some(year)
}

/// Compares the word, and what comes before its first dash: `x264-GROUP` counts as `x264`.
fn is_in(list: &[&str], word: &str) -> bool {
    let word = without_brackets(word).to_lowercase();
    let start = word.split('-').next().unwrap_or_default();
    list.contains(&word.as_str()) || list.contains(&start)
}

fn without_brackets(word: &str) -> &str {
    word.trim_matches(['(', ')', '[', ']'])
}

/// `S01E02`, `S01E01-E02`, `S01E01E02` or `1x02`, possibly followed by a dash and a group name.
fn episode_word(word: &str) -> Option<Episodes> {
    let word = without_brackets(word).to_lowercase();
    let (season, first, mut rest) = match word.strip_prefix('s') {
        Some(numbers) => {
            let (season, rest) = number(numbers, 2)?;
            let (first, rest) = number(rest.strip_prefix('e')?, 3)?;
            (season, first, rest)
        }
        None => {
            let (season, rest) = number(&word, 2)?;
            let (first, rest) = number(rest.strip_prefix('x')?, 3)?;
            (season, first, rest)
        }
    };

    let mut last = first;
    let second = rest.strip_prefix('-').unwrap_or(rest).strip_prefix('e');
    if let Some((episode, after)) = second.and_then(|digits| number(digits, 3)) {
        last = episode.max(first);
        rest = after;
    }
    // Something glued to the number: this is not an episode after all.
    let is_complete = rest.is_empty() || rest.starts_with('-');
    is_complete.then_some(Episodes {
        season,
        first,
        last,
    })
}

/// Reads a number of 1 to `max` digits at the start of the text. Returns it with what follows.
fn number(text: &str, max: usize) -> Option<(u16, &str)> {
    let length = text.bytes().take_while(u8::is_ascii_digit).count();
    if length > max {
        return None;
    }
    let (digits, rest) = text.split_at(length);
    Some((digits.parse().ok()?, rest)) // no digit at all: parse fails, so None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller] // a failure is reported at the line of the test, not here
    fn film(stem: &str, title: &str, year: Option<u16>) {
        let parsed = parse_film(stem);
        assert_eq!((parsed.title.as_str(), parsed.year), (title, year));
        assert_eq!(parsed.episodes, None);
    }

    #[track_caller]
    fn episode(stem: &str, title: &str, year: Option<u16>, numbers: (u16, u16, u16)) {
        let parsed = parse_episode(stem);
        assert_eq!((parsed.title.as_str(), parsed.year), (title, year));
        let (season, first, last) = numbers;
        assert_eq!(
            parsed.episodes,
            Some(Episodes {
                season,
                first,
                last
            })
        );
    }

    #[test]
    fn film_with_dots_and_technical_words() {
        film("the.matrix.1999.1080p.x264-GROUP", "the matrix", Some(1999));
    }

    #[test]
    fn film_with_a_year_between_parentheses() {
        film("Matrix (1999)", "Matrix", Some(1999));
    }

    #[test]
    fn year_at_the_start_belongs_to_the_title() {
        film(
            "2001.A.Space.Odyssey.1968.720p",
            "2001 A Space Odyssey",
            Some(1968),
        );
        film("1917.2019.MULTI.1080p", "1917", Some(2019));
        film("1917", "1917", None);
    }

    #[test]
    fn last_year_wins() {
        film(
            "Blade.Runner.2049.2017.BluRay",
            "Blade Runner 2049",
            Some(2017),
        );
    }

    #[test]
    fn year_after_a_technical_word_is_ignored() {
        film("Matrix.1080p.1999", "Matrix", None);
    }

    #[test]
    fn only_plausible_years_count() {
        film("Apollo.1899", "Apollo 1899", None);
        film("Apollo.1900", "Apollo", Some(1900));
        film("Apollo.2099", "Apollo", Some(2099));
        film("Apollo.2100", "Apollo 2100", None);
        film("Apollo.+199", "Apollo +199", None);
    }

    #[test]
    fn film_without_year() {
        film("matrix.1080p", "matrix", None);
        film("Matrix.x264-GROUP", "Matrix", None);
        film("Matrix [1080p]", "Matrix", None);
        film("Amelie.FRENCH.DVDRip", "Amelie", None);
    }

    #[test]
    fn group_at_the_start_is_dropped() {
        film("[Group] Amelie_2001", "Amelie", Some(2001));
    }

    #[test]
    fn title_between_brackets_is_kept() {
        film("[REC].2007.1080p", "[REC]", Some(2007));
        film("[REC].1080p", "[REC]", None);
        film("[REC]", "[REC]", None);
    }

    #[test]
    fn ordinary_words_can_be_part_of_the_title() {
        film("Web.Therapy.2008", "Web Therapy", Some(2008));
        film(
            "The.French.Dispatch.2021.MULTI.1080p",
            "The French Dispatch",
            Some(2021),
        );
    }

    #[test]
    fn usual_episode() {
        episode("Breaking.Bad.S01E02.720p", "Breaking Bad", None, (1, 2, 2));
        episode("Breaking Bad - s1e2", "Breaking Bad", None, (1, 2, 2));
        episode("Dark.S02E08-GROUP", "Dark", None, (2, 8, 8));
        episode("One.Piece.S01E143", "One Piece", None, (1, 143, 143));
    }

    #[test]
    fn several_episodes_in_one_file() {
        episode(
            "Doctor.Who.2005.S01E01-E02",
            "Doctor Who",
            Some(2005),
            (1, 1, 2),
        );
        episode("Doctor.Who.S01E01E02", "Doctor Who", None, (1, 1, 2));
        episode("Doctor.Who.S01E05E02", "Doctor Who", None, (1, 5, 5));
    }

    #[test]
    fn episode_with_a_cross() {
        episode("dark 1x03", "dark", None, (1, 3, 3));
    }

    #[test]
    fn things_that_only_look_like_episodes() {
        for stem in [
            "Breaking.Bad.Pilot",
            "Dark.1920x1080",
            "Dark.x264",
            "Dark.S01",
            "Dark.S01E",
            "Dark.S01E02abc",
            "Dark.S001E02",
        ] {
            assert_eq!(parse_episode(stem).episodes, None, "{stem}");
        }
        assert_eq!(
            parse_episode("Breaking.Bad.Pilot").title,
            "Breaking Bad Pilot"
        );
    }

    #[test]
    fn empty_names_do_not_panic() {
        for stem in ["", "...", "[", "[]", " _ "] {
            film(stem, stem.trim_matches(['.', ' ', '_']), None);
            assert_eq!(parse_episode(stem).episodes, None);
        }
    }

    #[test]
    fn normalise_removes_accents_and_punctuation() {
        assert_eq!(
            normalise("Le Fabuleux Destin d'Amélie Poulain"),
            "le fabuleux destin d amelie poulain"
        );
        assert_eq!(normalise("Cœur : ça & là !"), "coeur ca la");
        assert_eq!(
            normalise("ÀÁÂÃÄÅ ÇÑ ÈÉÊË ÌÍÎÏ ÒÓÔÕÖ ÙÚÛÜ ÝŸ Æ"),
            "aaaaaa cn eeee iiii ooooo uuuu yy ae"
        );
    }

    #[test]
    fn normalise_accepts_separate_accents() {
        assert_eq!(normalise("Ame\u{301}lie"), "amelie");
    }
}
