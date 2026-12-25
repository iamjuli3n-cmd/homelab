use std::path::{Path, PathBuf};

use crate::{Candidate, Episodes};

/// Linux refuses names over 255 bytes: this leaves room for the year, the id and the extension.
const MAX_TITLE_BYTES: usize = 150;

/// Path of a film inside the library:
/// `films/Matrix (1999) [tmdbid-603]/Matrix (1999) [tmdbid-603].mkv`.
pub fn film_path(film: &Candidate, extension: &str) -> PathBuf {
    let name = folder_name(film);
    let file = format!("{name}.{}", extension.to_lowercase());
    // join adds the separator of the system: / or \
    Path::new("films").join(name).join(file)
}

/// Path of an episode inside the library:
/// `series/Dark (2017) [tmdbid-70523]/Season 01/Dark S01E02.mkv`.
pub fn episode_path(series: &Candidate, episodes: Episodes, extension: &str) -> PathBuf {
    let Episodes {
        season,
        first,
        last,
    } = episodes;
    // {:02}: at least two digits, completed with zeros.
    let mut file = format!("{} S{season:02}E{first:02}", safe_title(&series.title));
    if last > first {
        file.push_str(&format!("-E{last:02}"));
    }
    file.push('.');
    file.push_str(&extension.to_lowercase());

    Path::new("series")
        .join(folder_name(series))
        .join(format!("Season {season:02}")) // Jellyfin needs the English word
        .join(file)
}

/// Path of a subtitle: the one of its video, with another ending, e.g. `.fr.forced.srt`.
pub fn subtitle_path(
    video: &Path,
    language: Option<&str>,
    forced: bool,
    extension: &str,
) -> PathBuf {
    let mut ending = String::new();
    if let Some(language) = language {
        ending.push_str(language);
        ending.push('.');
    }
    if forced {
        ending.push_str("forced.");
    }
    ending.push_str(&extension.to_lowercase());
    video.with_extension(ending) // replaces what follows the last dot
}

/// Reads the language and the "forced" flag in the name of a subtitle file, without extension.
pub fn subtitle_kind(stem: &str) -> (Option<&'static str>, bool) {
    let stem = stem.to_lowercase();
    let words = || stem.split(|c: char| !c.is_alphanumeric());
    // From the end: in "The.English.Patient.fr", the language is the last word.
    let language = words().rev().find_map(|word| match word {
        "fr" | "fre" | "fra" | "french" | "vff" | "vf" => Some("fr"),
        "en" | "eng" | "english" => Some("en"),
        _ => None,
    });
    (language, words().any(|word| word == "forced"))
}

fn folder_name(candidate: &Candidate) -> String {
    let title = safe_title(&candidate.title);
    let id = candidate.id;
    match candidate.year {
        Some(year) => format!("{title} ({year}) [tmdbid-{id}]"),
        None => format!("{title} [tmdbid-{id}]"),
    }
}

/// Makes a title usable as a file name. It comes from the internet: it must never be able to
/// point to another folder.
fn safe_title(title: &str) -> String {
    let mut safe = String::with_capacity(title.len());
    for c in title.chars() {
        match c {
            ':' => safe.push_str(" -"),
            '/' | '\\' => safe.push('-'),
            '*' | '?' | '"' | '<' | '>' | '|' => {}
            c if c.is_whitespace() => safe.push(' '),
            c if c.is_control() => {}
            c => safe.push(c),
        }
    }
    let safe = safe.split_whitespace().collect::<Vec<_>>().join(" ");
    let safe = safe.trim_matches(['.', ' ']);
    // An accent takes several bytes: cutting in the middle of one would panic.
    let safe = safe[..safe.floor_char_boundary(MAX_TITLE_BYTES)].trim_end_matches(['.', ' ']);
    if safe.is_empty() {
        "Sans titre".to_owned()
    } else {
        safe.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(id: u64, title: &str, year: Option<u16>) -> Candidate {
        Candidate {
            id,
            title: title.to_owned(),
            original_title: String::new(),
            year,
        }
    }

    fn episodes(season: u16, first: u16, last: u16) -> Episodes {
        Episodes {
            season,
            first,
            last,
        }
    }

    #[test]
    fn film() {
        assert_eq!(
            film_path(&candidate(603, "Matrix", Some(1999)), "MKV"),
            Path::new("films/Matrix (1999) [tmdbid-603]/Matrix (1999) [tmdbid-603].mkv")
        );
    }

    #[test]
    fn film_without_year() {
        assert_eq!(
            film_path(&candidate(603, "Matrix", None), "mp4"),
            Path::new("films/Matrix [tmdbid-603]/Matrix [tmdbid-603].mp4")
        );
    }

    #[test]
    fn episode() {
        let series = candidate(1396, "Breaking Bad", Some(2008));
        let folder = Path::new("series/Breaking Bad (2008) [tmdbid-1396]");
        for (numbers, expected) in [
            (episodes(1, 2, 2), "Season 01/Breaking Bad S01E02.mkv"),
            (episodes(1, 1, 2), "Season 01/Breaking Bad S01E01-E02.mkv"),
            (episodes(0, 1, 1), "Season 00/Breaking Bad S00E01.mkv"),
            (episodes(12, 143, 143), "Season 12/Breaking Bad S12E143.mkv"),
        ] {
            assert_eq!(episode_path(&series, numbers, "Mkv"), folder.join(expected));
        }
    }

    #[test]
    fn subtitles_follow_their_video() {
        // The dot of the title must not be mistaken for an extension.
        let video = Path::new("films/Mr. Nobody/Mr. Nobody.mkv");
        for (language, forced, expected) in [
            (Some("fr"), false, "Mr. Nobody.fr.srt"),
            (Some("fr"), true, "Mr. Nobody.fr.forced.srt"),
            (None, true, "Mr. Nobody.forced.srt"),
            (None, false, "Mr. Nobody.srt"),
        ] {
            assert_eq!(
                subtitle_path(video, language, forced, "SRT"),
                Path::new("films/Mr. Nobody").join(expected)
            );
        }
    }

    #[test]
    fn subtitle_language() {
        for (stem, expected) in [
            ("movie.fr.forced", (Some("fr"), true)),
            ("movie.eng", (Some("en"), false)),
            ("Movie_VFF", (Some("fr"), false)),
            ("movie", (None, false)),
            ("frozen.enforced", (None, false)), // only whole words count
            ("The.English.Patient.fr", (Some("fr"), false)),
            ("french.connection.1971", (Some("fr"), false)), // known limit
        ] {
            assert_eq!(subtitle_kind(stem), expected, "{stem}");
        }
        for word in ["fr", "fre", "fra", "french", "vff", "vf"] {
            assert_eq!(subtitle_kind(word).0, Some("fr"), "{word}");
        }
        for word in ["en", "eng", "english"] {
            assert_eq!(subtitle_kind(word).0, Some("en"), "{word}");
        }
    }

    #[test]
    fn forbidden_characters() {
        for (title, expected) in [
            ("Mission: Impossible", "Mission - Impossible"),
            ("2001 : L'Odyssée", "2001 - L'Odyssée"),
            ("Face/Off", "Face-Off"),
            ("Face\\Off", "Face-Off"),
            ("Et si...", "Et si"),
            ("  .hidden  film ", "hidden film"),
            ("a*b?c\"d<e>f|g", "abcdefg"),
            ("line\nbreak\u{7}\0", "line break"),
            ("???", "Sans titre"),
            ("", "Sans titre"),
        ] {
            assert_eq!(safe_title(title), expected, "{title:?}");
        }
    }

    #[test]
    fn title_cannot_leave_the_library() {
        for title in ["../../etc/passwd", "..", "/etc/passwd", "C:\\Windows"] {
            let path = film_path(&candidate(1, title, None), "mkv");
            assert_eq!(path.components().count(), 3, "{path:?}");
            assert!(path.starts_with("films"));
            assert!(path.iter().all(|part| part != ".."));
        }
    }

    #[test]
    fn long_titles_are_cut_between_two_characters() {
        // "é" is 2 bytes: after the "a", byte 150 falls in the middle of one.
        let title = format!("a{}", "é".repeat(150));
        assert_eq!(safe_title(&title), format!("a{}", "é".repeat(74)));

        let exact = "a".repeat(150);
        assert_eq!(safe_title(&exact), exact);

        let space_at_the_cut = format!("{} b", "a".repeat(149));
        assert_eq!(safe_title(&space_at_the_cut), "a".repeat(149));
    }
}
