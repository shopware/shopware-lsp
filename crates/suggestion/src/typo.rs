//! Conservative spelling fixes for diagnostics.

use std::borrow::Cow;

#[derive(Clone, Copy)]
pub enum Case {
    Sensitive,
    AsciiInsensitive,
}

impl Case {
    fn normalize(self, value: &str) -> Cow<'_, str> {
        match self {
            Self::AsciiInsensitive if value.bytes().any(|b| b.is_ascii_uppercase()) => {
                Cow::Owned(value.to_ascii_lowercase())
            }
            _ => Cow::Borrowed(value),
        }
    }
}

/// Pick a single spelling correction, preserving the original candidate and
/// its metadata. Adjacent transpositions count as one edit. Equally close
/// candidates suppress the fix, even if they have the same spelling.
///
/// This is for short identifiers. Bound work on arbitrary keys to 128 bytes
/// and skip candidates whose byte lengths differ by more than the edit budget.
/// Callers filter out ineligible candidates and choose the edit budget.
pub fn unique_closest_by<'a, T: ?Sized>(
    input: &str,
    candidates: impl IntoIterator<Item = &'a T>,
    case: Case,
    max_edits: usize,
    name: impl Fn(&T) -> &str,
) -> Option<&'a T> {
    if input.len() > 128 {
        return None;
    }
    let input = case.normalize(input);
    let mut best = max_edits.saturating_add(1);
    let mut selected = None;
    for candidate in candidates {
        let spelling = name(candidate);
        if spelling.len().abs_diff(input.len()) > max_edits {
            continue;
        }
        let distance = strsim::osa_distance(&input, &case.normalize(spelling));
        if distance < best {
            best = distance;
            selected = Some(candidate);
        } else if distance == best {
            selected = None;
        }
    }
    selected
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tie_suppresses_the_fix_until_a_closer_match_appears() {
        for names in [["count", "court"], ["court", "count"], ["count", "count"]] {
            assert_eq!(
                unique_closest_by("cout", names, Case::Sensitive, 1, |s| s),
                None
            );
        }
        for names in [["count", "court", "cout"], ["cout", "court", "count"]] {
            assert_eq!(
                unique_closest_by("cout", names, Case::Sensitive, 1, |s| s),
                Some("cout")
            );
        }
    }

    #[test]
    fn preserves_metadata_case_and_the_callers_edit_budget() {
        let fields = [("productNumber", 42)];
        let find = |value: &str, case, edits| {
            unique_closest_by(value, &fields, case, edits, |field| field.0)
        };
        assert_eq!(find("prodcutNumber", Case::Sensitive, 1), Some(&fields[0]));
        assert_eq!(find("prodcutnumber", Case::Sensitive, 1), None);
        assert_eq!(find("prodcutnumber", Case::Sensitive, 2), Some(&fields[0]));
        assert_eq!(
            find("prodcutnumber", Case::AsciiInsensitive, 1),
            Some(&fields[0])
        );
        assert_eq!(
            find("productnumber", Case::AsciiInsensitive, 0),
            Some(&fields[0])
        );
        assert_eq!(find("prodcutNumber", Case::AsciiInsensitive, 0), None);
    }

    #[test]
    fn long_inputs_do_not_visit_candidates() {
        let names =
            std::iter::from_fn(|| -> Option<&str> { panic!("unexpected candidate lookup") });
        assert_eq!(
            unique_closest_by(&"a".repeat(129), names, Case::Sensitive, 1, |s| s),
            None
        );
    }
}
