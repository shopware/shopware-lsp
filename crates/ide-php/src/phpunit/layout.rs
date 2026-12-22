//! Match the same namespace suffix under a package's source and test roots.
use std::path::{Path, PathBuf};
use swlsp_php_project::Psr4Mapping;

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Target {
    pub name: String,
    pub path: PathBuf,
    pub suite: Option<Suite>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Suite {
    Unit,
    General,
    Other,
}

fn test_root(mapping: &Psr4Mapping) -> Option<Suite> {
    let path = mapping.root.file_name()?.to_str()?;
    let namespace = mapping.namespace.trim_matches('\\');
    let last = namespace.rsplit('\\').next()?;
    let is_tests = |s: &str| s.eq_ignore_ascii_case("tests") || s.eq_ignore_ascii_case("test");
    if is_tests(path) || is_tests(last) {
        return Some(Suite::General);
    }
    if namespace.split('\\').any(is_tests)
        || mapping
            .root
            .parent()?
            .file_name()?
            .to_str()
            .is_some_and(is_tests)
    {
        return Some(
            if last.eq_ignore_ascii_case("unit") || path.eq_ignore_ascii_case("unit") {
                Suite::Unit
            } else {
                Suite::Other
            },
        );
    }
    None
}

fn target(mapping: &Psr4Mapping, suffix: &str) -> Target {
    let prefix = mapping.namespace.trim_matches('\\');
    let name = if prefix.is_empty() {
        suffix.to_owned()
    } else {
        format!("{prefix}\\{suffix}")
    };
    let mut path = mapping.root.clone();
    path.extend(suffix.split('\\'));
    path.set_extension("php");
    Target {
        name,
        path,
        suite: test_root(mapping),
    }
}

pub(super) fn targets(
    mappings: &[Psr4Mapping],
    file: &Path,
    class: &str,
    test: bool,
) -> Vec<Target> {
    let mut result = Vec::new();
    for mapping in mappings {
        if test_root(mapping).is_some() != test {
            continue;
        }
        let Some(suffix) = class.strip_prefix(&mapping.namespace) else {
            continue;
        };
        if suffix.is_empty() || target(mapping, suffix).path != file {
            continue;
        }
        let relative = if test {
            let Some(value) = suffix.strip_suffix("Test") else {
                continue;
            };
            if value.is_empty() || value.ends_with('\\') {
                continue;
            }
            value.to_owned()
        } else {
            format!("{suffix}Test")
        };
        for other in mappings {
            if test_root(other).is_some() != test {
                result.push(target(other, &relative));
                // A single Tests mapping can contain separate suite folders.
                // Look up existing tests there, but only generate under an
                // explicitly mapped root.
                if !test && test_root(other) == Some(Suite::General) {
                    for suite in ["Unit", "Integration"] {
                        let mut nested = target(other, &format!("{suite}\\{relative}"));
                        nested.suite = Some(Suite::Other);
                        result.push(nested);
                    }
                } else if test
                    && test_root(mapping) == Some(Suite::General)
                    && let Some((suite, rest)) = relative.split_once('\\')
                    && matches!(suite, "Unit" | "Integration")
                {
                    result.push(target(other, rest));
                }
            }
        }
    }
    result.sort();
    result.dedup();
    result
}

/// Generate only when the best explicitly mapped destination is unique.
pub(super) fn destination(mut candidates: Vec<Target>) -> Option<Target> {
    candidates.retain(|t| matches!(t.suite, Some(Suite::Unit | Suite::General)));
    candidates.sort_by_key(|t| t.suite);
    let mut iter = candidates.into_iter();
    let first = iter.next()?;
    iter.next()
        .is_none_or(|next| next.suite != first.suite)
        .then_some(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mapping(prefix: &str, root: &str) -> Psr4Mapping {
        Psr4Mapping {
            namespace: prefix.into(),
            root: root.into(),
        }
    }

    #[test]
    fn matches_nested_suites_but_only_generates_at_an_unambiguous_mapping() {
        let mut mappings = vec![mapping("App\\", "src"), mapping("Spec\\", "tests")];
        let candidates = |roots: &[Psr4Mapping]| {
            targets(
                roots,
                Path::new("src/Entity/Cart.php"),
                "App\\Entity\\Cart",
                false,
            )
        };
        let nested = candidates(&mappings);
        let test = nested
            .iter()
            .find(|t| t.name == "Spec\\Unit\\Entity\\CartTest")
            .unwrap();
        let sources = targets(&mappings, &test.path, &test.name, true);
        assert!(sources.iter().any(|t| t.name == "App\\Entity\\Cart"));
        assert_eq!(
            destination(nested).unwrap().path,
            Path::new("tests/Entity/CartTest.php")
        );
        mappings.push(mapping("Other\\Tests\\", "spec"));
        assert!(destination(candidates(&mappings)).is_none());
        mappings.push(mapping("Spec\\Unit\\", "tests/Unit"));
        assert_eq!(
            destination(candidates(&mappings)).unwrap().path,
            Path::new("tests/Unit/Entity/CartTest.php")
        );
        assert!(
            targets(
                &mappings,
                Path::new("src/Elsewhere.php"),
                "App\\Entity\\Cart",
                false
            )
            .is_empty()
        );
    }
}
