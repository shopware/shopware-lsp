//! Cheap byte-level screening of files that may register DBAL types: an ASCII
//! case-folding SIMD Aho-Corasick matcher with early exit.

use std::sync::LazyLock;

use swlsp_indexer::ParsedFile;
use swlsp_textutil::FoldAsciiFlagMatcher;

pub(crate) type Flags = u16;

pub(crate) const TYPE_CANDIDATE: Flags = 1;
const EXTENSION_MARKER: Flags = 1 << 1;
const NAME_MARKER: Flags = 1 << 2;
const DBAL_MARKER: Flags = 1 << 3;
const TYPES_MARKER: Flags = 1 << 4;
const TYPE_TAG_MARKER: Flags = 1 << 5;

const PHP_EXTENSION_MARKERS: Flags = EXTENSION_MARKER | NAME_MARKER | DBAL_MARKER | TYPES_MARKER;
const YAML_MARKERS: Flags = NAME_MARKER | DBAL_MARKER | TYPES_MARKER;
const XML_MARKERS: Flags = DBAL_MARKER | TYPE_TAG_MARKER;

static PHP: LazyLock<FoldAsciiFlagMatcher> = LazyLock::new(|| {
    FoldAsciiFlagMatcher::new(&[
        ("addtype", TYPE_CANDIDATE),
        ("overridetype", TYPE_CANDIDATE),
        ("gettyperegistry", TYPE_CANDIDATE),
        ("extension", EXTENSION_MARKER),
        ("doctrine", NAME_MARKER),
        ("dbal", DBAL_MARKER),
        ("types", TYPES_MARKER),
    ])
});

static YAML: LazyLock<FoldAsciiFlagMatcher> = LazyLock::new(|| {
    FoldAsciiFlagMatcher::new(&[
        ("doctrine:", NAME_MARKER),
        ("dbal:", DBAL_MARKER),
        ("types:", TYPES_MARKER),
    ])
});

static XML: LazyLock<FoldAsciiFlagMatcher> = LazyLock::new(|| {
    FoldAsciiFlagMatcher::new(&[
        ("dbal", DBAL_MARKER),
        ("<doctrine:type", TYPE_TAG_MARKER),
        ("<type", TYPE_TAG_MARKER),
    ])
});

fn all(markers: Flags, required: Flags) -> bool {
    markers & required == required
}

/// `TYPE_CANDIDATE` when the file may contain a DBAL type registration.
pub(crate) fn doctrine_candidates(file: &ParsedFile) -> Flags {
    let content = file.content();
    let mut markers = match file.extension() {
        ".php" => {
            let mut markers = PHP.matches_until(content, |found| {
                found & TYPE_CANDIDATE != 0 || all(found, PHP_EXTENSION_MARKERS)
            });
            if markers & TYPE_CANDIDATE == 0 && all(markers, PHP_EXTENSION_MARKERS) {
                markers |= TYPE_CANDIDATE;
            }
            markers
        }
        ".yaml" | ".yml" => {
            let mut markers = YAML.matches_until(content, |found| all(found, YAML_MARKERS));
            if all(markers, YAML_MARKERS) {
                markers |= TYPE_CANDIDATE;
            }
            markers
        }
        ".xml" => {
            let mut markers = XML.matches_until(content, |found| all(found, XML_MARKERS));
            if all(markers, XML_MARKERS) {
                markers |= TYPE_CANDIDATE;
            }
            markers
        }
        _ => 0,
    };
    markers &= TYPE_CANDIDATE;
    markers
}
