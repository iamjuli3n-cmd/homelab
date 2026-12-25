use crate::{Candidate, ParsedName, normalise};

/// Most candidates offered in a question.
const MAX_CANDIDATES: usize = 5;

/// What to do with the results of a search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Only one title is possible.
    Certain(Candidate),
    /// Somebody has to choose. At most 5 candidates, in the order of TMDB, maybe none.
    Ask(Vec<Candidate>),
}

/// Compares the name of a file with the results of TMDB. Never guesses: in doubt, asks.
pub fn decide(name: &ParsedName, results: &[Candidate]) -> Decision {
    let certain = match name.year {
        Some(year) => {
            let mut matching = results
                .iter()
                .filter(|result| result.year == Some(year) && same_title(name, result));
            // A second match makes the first one uncertain.
            match (matching.next(), matching.next()) {
                (Some(only), None) => Some(only),
                _ => None,
            }
        }
        // Without a year, a single result is needed: remakes often share their title.
        None => match results {
            [only] if same_title(name, only) => Some(only),
            _ => None,
        },
    };
    match certain {
        Some(candidate) => Decision::Certain(candidate.clone()),
        None => Decision::Ask(results.iter().take(MAX_CANDIDATES).cloned().collect()),
    }
}

fn same_title(name: &ParsedName, result: &Candidate) -> bool {
    let wanted = normalise(&name.title);
    // Titles made of punctuation only become empty: they would all be equal.
    !wanted.is_empty()
        && (wanted == normalise(&result.title) || wanted == normalise(&result.original_title))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse_film;

    fn candidate(id: u64, title: &str, original_title: &str, year: Option<u16>) -> Candidate {
        Candidate {
            id,
            title: title.to_owned(),
            original_title: original_title.to_owned(),
            year,
        }
    }

    fn matrix() -> Candidate {
        candidate(603, "Matrix", "The Matrix", Some(1999))
    }

    fn reloaded() -> Candidate {
        candidate(604, "Matrix Reloaded", "The Matrix Reloaded", Some(2003))
    }

    #[test]
    fn exact_title_and_year_among_several_results() {
        let results = [reloaded(), matrix()];
        // Through the original title, then through the French one.
        for name in ["the.matrix.1999.1080p", "Matrix (1999)"] {
            let decision = decide(&parse_film(name), &results);
            assert_eq!(decision, Decision::Certain(matrix()), "{name}");
        }
    }

    #[test]
    fn accents_and_case_do_not_matter() {
        let amelie = candidate(
            194,
            "Le Fabuleux Destin d'Amélie Poulain",
            "Le Fabuleux Destin d'Amélie Poulain",
            Some(2001),
        );
        let name = parse_film("le.fabuleux.destin.d.AMELIE.poulain.2001");
        assert_eq!(
            decide(&name, std::slice::from_ref(&amelie)),
            Decision::Certain(amelie)
        );
    }

    #[test]
    fn two_films_with_the_same_title_and_year() {
        let results = [matrix(), candidate(9, "Matrix", "Matrix", Some(1999))];
        assert_eq!(
            decide(&parse_film("Matrix 1999"), &results),
            Decision::Ask(results.to_vec())
        );
    }

    #[test]
    fn another_year_or_no_year_is_a_doubt() {
        for year in [Some(1998), Some(2000), None] {
            let results = [candidate(603, "Matrix", "The Matrix", year)];
            assert_eq!(
                decide(&parse_film("Matrix 1999"), &results),
                Decision::Ask(results.to_vec()),
                "{year:?}"
            );
        }
    }

    #[test]
    fn right_year_but_another_title() {
        assert_eq!(
            decide(&parse_film("Matrices 1999"), &[matrix()]),
            Decision::Ask(vec![matrix()])
        );
    }

    #[test]
    fn without_year_several_results_are_a_doubt() {
        let results = [matrix(), reloaded()];
        assert_eq!(
            decide(&parse_film("matrix"), &results),
            Decision::Ask(results.to_vec())
        );
    }

    #[test]
    fn without_year_a_single_result_must_have_the_same_title() {
        assert_eq!(
            decide(&parse_film("matrix"), &[matrix()]),
            Decision::Certain(matrix())
        );
        assert_eq!(
            decide(&parse_film("matrix"), &[reloaded()]),
            Decision::Ask(vec![reloaded()])
        );
    }

    #[test]
    fn no_result() {
        for name in ["Matrix 1999", "matrix"] {
            assert_eq!(decide(&parse_film(name), &[]), Decision::Ask(Vec::new()));
        }
    }

    #[test]
    fn at_most_five_candidates() {
        let results: Vec<_> = (0..12)
            .map(|id| candidate(id, "Other", "Other", Some(1999)))
            .collect();
        assert_eq!(
            decide(&parse_film("Matrix 1999"), &results),
            Decision::Ask(results[..5].to_vec())
        );
    }

    #[test]
    fn titles_without_letters_are_never_equal() {
        let results = [candidate(1, "???", "!!!", Some(1999))];
        assert_eq!(
            decide(&parse_film("--- 1999"), &results),
            Decision::Ask(results.to_vec())
        );
    }
}
