//! Workspace symbols for Twig templates, blocks, macros, functions, filters,
//! and Symfony UX Twig/Live components.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use swlsp_lsp::{Context, ProviderResult, WorkspaceSymbolProvider};
use swlsp_lsp_protocol as protocol;
use swlsp_lsp_protocol::SymbolKind;
use swlsp_syntax::{LineIndex, TextRange};
use swlsp_textutil::lowercase;
use swlsp_twig::TwigIndexer;
use swlsp_twigcomponent::Index as ComponentIndex;

const MAX_COLLECTED_SYMBOLS: usize = 500;

pub struct TwigWorkspaceSymbolProvider {
    twig: Option<Arc<TwigIndexer>>,
}

impl TwigWorkspaceSymbolProvider {
    pub fn new(twig: Option<Arc<TwigIndexer>>) -> Self {
        Self { twig }
    }
}

pub struct TwigComponentWorkspaceSymbolProvider {
    components: Option<Arc<ComponentIndex>>,
}

impl TwigComponentWorkspaceSymbolProvider {
    pub fn new(components: Option<Arc<ComponentIndex>>) -> Self {
        Self { components }
    }
}

#[derive(Clone, Debug, Default)]
struct Candidate {
    name: String,
    container: String,
    path: String,
    range: TextRange,
    line: i64,
    kind: Option<SymbolKind>,
    score: u8,
}

impl WorkspaceSymbolProvider for TwigWorkspaceSymbolProvider {
    fn workspace_symbols(
        &self,
        ctx: &Context,
        query: &str,
    ) -> ProviderResult<Vec<protocol::SymbolInformation>> {
        let Some(twig) = &self.twig else {
            return Ok(Vec::new());
        };
        let query = query.trim();
        let mut candidates = Vec::new();
        let mut push = |mut current: Candidate| {
            let Some(score) = symbol_match_score(query, &[&current.name, &current.container])
            else {
                return;
            };
            if current.name.is_empty() || current.path.is_empty() {
                return;
            }
            current.score = score;
            candidates.push(current);
        };
        for name in twig.get_all_template_files()? {
            if symbol_match_score(query, &[&name, "Twig template"]).is_none() {
                continue;
            }
            for file in twig.get_twig_files_by_rel_path(&name)? {
                push(Candidate {
                    name: name.clone(),
                    container: "Twig template".to_owned(),
                    path: file.path,
                    kind: Some(SymbolKind::FILE),
                    ..Candidate::default()
                });
            }
        }
        for block in twig.get_all_template_blocks()? {
            push(Candidate {
                name: block.name,
                container: "Twig block".to_owned(),
                path: block.file_path,
                range: block.range,
                line: block.line,
                kind: Some(SymbolKind::FIELD),
                ..Candidate::default()
            });
        }
        for macro_ in twig.get_all_macros()? {
            push(Candidate {
                container: format!("Twig macro · {}", macro_.signature()),
                name: macro_.name,
                path: macro_.file_path,
                range: macro_.name_range,
                kind: Some(SymbolKind::FUNCTION),
                ..Candidate::default()
            });
        }
        for function in twig.get_all_twig_functions()? {
            push(Candidate {
                name: function.name,
                container: "Twig function".to_owned(),
                path: function.file_path,
                line: function.line,
                kind: Some(SymbolKind::FUNCTION),
                ..Candidate::default()
            });
        }
        for filter in twig.get_all_twig_filters()? {
            push(Candidate {
                name: filter.name,
                container: "Twig filter".to_owned(),
                path: filter.file_path,
                line: filter.line,
                kind: Some(SymbolKind::FUNCTION),
                ..Candidate::default()
            });
        }
        ctx.check()?;
        finish_candidates(ctx, candidates)
    }
}

impl WorkspaceSymbolProvider for TwigComponentWorkspaceSymbolProvider {
    fn workspace_symbols(
        &self,
        ctx: &Context,
        query: &str,
    ) -> ProviderResult<Vec<protocol::SymbolInformation>> {
        let Some(components) = &self.components else {
            return Ok(Vec::new());
        };
        let query = query.trim();
        let mut candidates = Vec::new();
        for component in components.components()? {
            ctx.check()?;
            let mut container = if component.live {
                "Live component".to_owned()
            } else {
                "Twig component".to_owned()
            };
            if !component.class.is_empty() {
                container.push_str(" · ");
                container.push_str(&component.class);
            }
            let Some(score) = symbol_match_score(query, &[&component.name, &container]) else {
                continue;
            };
            if component.name.is_empty() || component.file.is_empty() {
                continue;
            }
            candidates.push(Candidate {
                name: component.name,
                container,
                path: component.file,
                range: component.name_range,
                kind: Some(SymbolKind::CLASS),
                score,
                ..Candidate::default()
            });
        }
        finish_candidates(ctx, candidates)
    }
}

fn finish_candidates(
    ctx: &Context,
    mut candidates: Vec<Candidate>,
) -> ProviderResult<Vec<protocol::SymbolInformation>> {
    candidates.sort_by(|left, right| {
        left.score
            .cmp(&right.score)
            .then_with(|| lowercase(&left.name).cmp(&lowercase(&right.name)))
            .then_with(|| left.container.cmp(&right.container))
            .then_with(|| left.path.cmp(&right.path))
            .then_with(|| left.range.start().cmp(&right.range.start()))
    });
    candidates.truncate(MAX_COLLECTED_SYMBOLS);

    let mut result = Vec::with_capacity(candidates.len());
    let mut seen = HashSet::with_capacity(candidates.len());
    let mut sources: HashMap<String, Option<LineIndex>> = HashMap::new();
    for current in candidates {
        ctx.check()?;
        let Some(location) = symbol_location(&current, &mut sources) else {
            continue;
        };
        let key = (
            lowercase(&current.name),
            current.container.clone(),
            location.uri.clone(),
            current.range,
        );
        if !seen.insert(key) {
            continue;
        }
        result.push(protocol::SymbolInformation {
            name: current.name,
            kind: current.kind.unwrap_or(SymbolKind::NULL),
            location,
            container_name: current.container,
            priority: 0,
        });
    }
    Ok(result)
}

fn symbol_match_score(query: &str, values: &[&str]) -> Option<u8> {
    let query = lowercase(query.trim());
    if query.is_empty() {
        return Some(3);
    }
    let mut best = 4;
    for value in values {
        let value = lowercase(value);
        if value == query {
            best = 0;
        } else if value.starts_with(&query) {
            best = best.min(1);
        } else if value.contains(&query) {
            best = best.min(2);
        }
    }
    (best < 4).then_some(best)
}

fn symbol_location(
    current: &Candidate,
    sources: &mut HashMap<String, Option<LineIndex>>,
) -> Option<protocol::Location> {
    if current.path.is_empty() {
        return None;
    }
    let uri = swlsp_uriutil::file_uri(&current.path);
    if !current.range.is_empty() {
        let line_index = sources
            .entry(current.path.clone())
            .or_insert_with(|| {
                std::fs::read(&current.path)
                    .ok()
                    .map(|source| LineIndex::new(String::from_utf8_lossy(&source).into_owned()))
            })
            .as_ref()?;
        return Some(protocol::Location {
            uri,
            range: swlsp_lsp::protocol_range(line_index, current.range),
        });
    }
    let mut location = protocol::Location {
        uri,
        range: protocol::Range::default(),
    };
    if current.line > 0 {
        let line = (current.line - 1) as u32;
        location.range.start.line = line;
        location.range.end.line = line;
    }
    Some(location)
}

#[cfg(test)]
mod tests {
    use super::*;
    use swlsp_store::{Indexer, ParsedFile};
    use swlsp_uriutil::file_uri;

    #[test]
    fn twig_workspace_symbols_find_templates_blocks_macros_and_extensions() {
        let root_dir = tempfile::tempdir().unwrap();
        let cache_dir = tempfile::tempdir().unwrap();
        let twig = Arc::new(TwigIndexer::new(cache_dir.path(), None).unwrap());
        let template_path = root_dir.path().join("templates/product/card.html.twig");
        let extension_path = root_dir.path().join("src/Twig/CatalogExtension.php");
        let template_source =
            "{% macro badge(label) %}{% endmacro %}\n{% block card_body %}{% endblock %}\n";
        let extension_source = r"<?php
namespace App\Twig;
use Twig\Extension\AbstractExtension;
use Twig\TwigFilter;
use Twig\TwigFunction;
final class CatalogExtension extends AbstractExtension {
    public function getFunctions(): array { return [new TwigFunction('price_tag', [$this, 'priceTag'])]; }
    public function getFilters(): array { return [new TwigFilter('slug_label', [$this, 'slugLabel'])]; }
}
";
        for (path, source) in [
            (&template_path, template_source),
            (&extension_path, extension_source),
        ] {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, source).unwrap();
            twig.index(&ParsedFile::new(
                path.to_string_lossy().into_owned(),
                source.as_bytes().to_vec(),
            ))
            .unwrap();
        }

        let provider = TwigWorkspaceSymbolProvider::new(Some(twig));
        for (query, name, container, kind) in [
            (
                "product/card.html.twig",
                "product/card.html.twig",
                "Twig template",
                SymbolKind::FILE,
            ),
            ("card_body", "card_body", "Twig block", SymbolKind::FIELD),
            ("badge", "badge", "Twig macro", SymbolKind::FUNCTION),
            (
                "price_tag",
                "price_tag",
                "Twig function",
                SymbolKind::FUNCTION,
            ),
            (
                "slug_label",
                "slug_label",
                "Twig filter",
                SymbolKind::FUNCTION,
            ),
        ] {
            let symbols = provider
                .workspace_symbols(&Context::background(), query)
                .unwrap();
            assert!(
                symbols.iter().any(|sym| {
                    sym.name == name && sym.container_name.contains(container) && sym.kind == kind
                }),
                "{query}: not found in {symbols:#?}"
            );
        }
    }

    #[test]
    fn twig_component_workspace_symbols_find_declared_components() {
        let root_dir = tempfile::tempdir().unwrap();
        let cache_dir = tempfile::tempdir().unwrap();
        let components = Arc::new(ComponentIndex::new(cache_dir.path(), None).unwrap());
        let component_path = root_dir.path().join("src/Twig/Components/Alert.php");
        let source = r"<?php
namespace App\Twig\Components;
use Symfony\UX\TwigComponent\Attribute\AsTwigComponent;
#[AsTwigComponent(name: 'Alert')]
final class Alert {}
";
        std::fs::create_dir_all(component_path.parent().unwrap()).unwrap();
        std::fs::write(&component_path, source).unwrap();
        let path_str = component_path.to_string_lossy().into_owned();
        components
            .index(&ParsedFile::new(
                path_str.clone(),
                source.as_bytes().to_vec(),
            ))
            .unwrap();

        let provider = TwigComponentWorkspaceSymbolProvider::new(Some(components));
        let symbols = provider
            .workspace_symbols(&Context::background(), "Alert")
            .unwrap();
        let alert = symbols
            .iter()
            .find(|sym| sym.name == "Alert" && sym.container_name.contains("Twig component"))
            .unwrap_or_else(|| panic!("Alert component symbol not found in {symbols:#?}"));
        assert_eq!(alert.kind, SymbolKind::CLASS);
        assert_eq!(alert.location.uri, file_uri(&path_str));
        assert_ne!(alert.location.range.start, alert.location.range.end);
    }
}
