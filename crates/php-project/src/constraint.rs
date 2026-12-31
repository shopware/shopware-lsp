//! Numeric Composer constraints for PHP and package support floors.

use crate::Version;

// Keep the fourth component until after intersection. Shopware releases
// such as 6.4.1.0 and 6.4.1.1 can be on opposite sides of a bound.
type Release = [u32; 4];

/// Return the lowest supported release across viable alternatives. An
/// unbounded or unrecognised branch leaves the package minimum unknown.
pub fn constraint_lower_bound(constraint: &str) -> Option<Version> {
    let mut lowest = None;
    for branch in branches(constraint) {
        let range = Range::parse(branch.trim())?;
        if let Some(first) = range.first()? {
            lowest = Some(lowest.map_or(first, |old: Release| old.min(first)));
        }
    }
    let [major, minor, patch, _] = lowest?;
    Some(Version::new(major.into(), minor.into(), patch.into()))
}

/// Whether `constraint` allows a release from `from` up to, but without,
/// `until`. `None` when a part of it is not understood.
pub fn constraint_allows(constraint: &str, from: Version, until: Version) -> Option<bool> {
    let (from, until) = (release(from)?, release(until)?);
    let mut allowed = false;
    for branch in branches(constraint) {
        let mut range = Range::parse(branch.trim())?;
        range.lower = Some(range.lower.map_or(from, |lower| lower.max(from)));
        range.upper = Some(range.upper.map_or(until, |upper| upper.min(until)));
        allowed |= range.first()?.is_some();
    }
    Some(allowed)
}

fn release(version: Version) -> Option<Release> {
    Some([
        version.major.try_into().ok()?,
        version.minor.try_into().ok()?,
        version.patch.try_into().ok()?,
        0,
    ])
}

fn branches(constraint: &str) -> impl Iterator<Item = &str> {
    let mut rest = Some(constraint);
    std::iter::from_fn(move || {
        let current = rest?;
        match current.find('|') {
            Some(index) => {
                let branch = &current[..index];
                let after = &current[index + 1..];
                rest = Some(after.strip_prefix('|').unwrap_or(after));
                Some(branch)
            }
            None => {
                rest = None;
                Some(current)
            }
        }
    })
}

#[derive(Default)]
struct Range {
    lower: Option<Release>,
    // Exclusive upper bound.
    upper: Option<Release>,
    // Excluded half-open `[start, end)` intervals.
    excluded: Vec<(Release, Release)>,
}

impl Range {
    fn parse(branch: &str) -> Option<Self> {
        let mut range = Self::default();
        if let Some((left, right)) = branch.split_once(" - ") {
            range.lower = Some(number(left.trim())?.0);
            let (end, precision, _) = number(right.trim())?;
            range.upper = Some(next(end, if precision < 3 { precision } else { 4 })?);
            return Some(range);
        }
        let mut terms = branch
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|s| !s.is_empty());
        while let Some(term) = terms.next() {
            let value = term.trim_start_matches(['<', '>', '=', '!', '^', '~']);
            let operator = term.strip_suffix(value)?;
            let value = if value.is_empty() {
                terms.next()?
            } else {
                value
            };
            if value == "*" {
                continue;
            }
            let (release, precision, wildcard) = number(value)?;
            let high_precision = if wildcard || precision < 3 {
                precision
            } else {
                4
            };
            let mut start = release;
            let upper = match operator {
                "!=" => {
                    let end = next(release, if wildcard { precision } else { 4 })?;
                    range.excluded.push((release, end));
                    continue;
                }
                "<" => Some(release),
                "<=" => Some(next(release, high_precision)?),
                ">" => {
                    start = next(release, high_precision)?;
                    None
                }
                ">=" => None,
                "^" => {
                    let significant = release.iter().take(precision).position(|&n| n != 0);
                    Some(next(release, significant.map_or(precision, |i| i + 1))?)
                }
                "~" => Some(next(release, precision.saturating_sub(1).max(1))?),
                "" | "=" | "==" => Some(next(release, if wildcard { precision } else { 4 })?),
                _ => return None,
            };
            if !matches!(operator, "<" | "<=") {
                range.lower = Some(range.lower.map_or(start, |lower| lower.max(start)));
            }
            if let Some(end) = upper {
                range.upper = Some(range.upper.map_or(end, |upper| upper.min(end)));
            }
        }
        Some(range)
    }

    // Distinguish an impossible intersection from a missing lower bound.
    fn first(mut self) -> Option<Option<Release>> {
        let mut candidate = self.lower?;
        self.excluded.sort_unstable();
        for (start, end) in self.excluded {
            if start <= candidate && candidate < end {
                candidate = end;
            }
        }
        Some(
            self.upper
                .is_none_or(|end| candidate < end)
                .then_some(candidate),
        )
    }
}

fn number(value: &str) -> Option<(Release, usize, bool)> {
    let numeric = value
        .trim_start_matches(['v', 'V'])
        .split(['-', '+', '@'])
        .next()?;
    let mut release = [0; 4];
    let mut precision = 0;
    let mut wildcard = false;
    for part in numeric.split('.') {
        if matches!(part, "*" | "x" | "X") {
            wildcard = true;
            continue;
        }
        if wildcard {
            return None;
        }
        *release.get_mut(precision)? = part.parse().ok()?;
        precision += 1;
    }
    (precision > 0).then_some((release, precision, wildcard))
}

fn next(mut release: Release, precision: usize) -> Option<Release> {
    let (prefix, suffix) = release.split_at_mut_checked(precision)?;
    let component = prefix.last_mut()?;
    *component = component.checked_add(1)?;
    suffix.fill(0);
    Some(release)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_constraint_allows_the_releases_it_overlaps() {
        let allows = |constraint, minor| {
            constraint_allows(
                constraint,
                Version::new(6, minor, 0),
                Version::new(6, minor + 1, 0),
            )
        };
        for (constraint, expected) in [
            ("~6.6.0 || ~6.7.0", [false, true, true]),
            ("~6.6.0||~6.7.0", [false, true, true]),
            (">=6.5.8.0 <6.8", [true, true, true]),
            (">=6.7.0.0 <6.8.0.0", [false, false, true]),
            ("~6.7", [false, false, true]),
            ("6.6.*", [false, true, false]),
            ("v6.7.17.1", [false, false, true]),
            ("6.5.0 - 6.6.4", [true, true, false]),
            ("*", [true, true, true]),
            ("<6.6", [true, false, false]),
            ("~6.4.0", [false, false, false]),
        ] {
            assert_eq!(
                [5, 6, 7].map(|minor| allows(constraint, minor)),
                expected.map(Some),
                "{constraint}"
            );
        }
        assert_eq!(allows("dev-trunk", 7), None);
    }

    #[test]
    fn impossible_branches_do_not_lower_the_minimum() {
        for impossible in [
            "^8.1 <8.1",
            ">=8.1 < 8.0",
            "8.1 !=8.1",
            "8.1.* !=8.1.*",
            "8.1.* >=8.2",
            "~8.1.0 >=8.2",
            ">8.1 <=8.1",
            "8.2 - 8.1",
        ] {
            assert_eq!(constraint_lower_bound(impossible), None, "{impossible}");
            assert_eq!(
                constraint_lower_bound(&format!("{impossible} || ^8.3")),
                Some(Version::new(8, 3, 0)),
                "{impossible}"
            );
        }
        for (viable, expected) in [
            ("^8.1 <=8.1", Version::new(8, 1, 0)),
            ("8.1.* !=8.1.0", Version::new(8, 1, 0)),
            (">=8.1 !=8.1 <8.2", Version::new(8, 1, 0)),
            ("8.1 - 8.2", Version::new(8, 1, 0)),
            (">=8.1.1 <=8.1", Version::new(8, 1, 1)),
            (">8.1", Version::new(8, 2, 0)),
            (">=8.1 !=8.1.*", Version::new(8, 2, 0)),
            (">=8.1 !=8.1.* !=8.2.*", Version::new(8, 3, 0)),
        ] {
            assert_eq!(constraint_lower_bound(viable), Some(expected), "{viable}");
        }
        assert_eq!(
            constraint_lower_bound(">6.4.1.0 <=6.4.1.1 || ^6.5"),
            Some(Version::new(6, 4, 1))
        );
        assert_eq!(constraint_lower_bound("^8.1 ||| ^8.2"), None);
    }
}
