//! Component inputs, combining indexed declarations with unsaved edits.
use super::*;
use std::collections::BTreeSet;
use std::sync::OnceLock;
use swlsp_php_resolver::MemberResolver;
use swlsp_php_semantic::{Document, SymbolKind};
use swlsp_php_types::Type;
use swlsp_syntax::{LineIndex, Tree};

/// Data accepted at a call site. Template aliases and computed getters are
/// deliberately separate from writable properties and mount parameters.
#[derive(Debug)]
pub struct PropInput {
    pub name: String,
    pub file: String,
    pub ty: Option<Type>,
    pub required: bool,
    pub template: bool,
}

#[derive(Default)]
pub(super) struct ResolvedProps {
    exposed: Vec<Prop>,
    inputs: Arc<[PropInput]>,
}

pub(super) struct OpenProps {
    tree: Tree,
    lines: Arc<LineIndex>,
    props: Vec<Prop>,
    document: OnceLock<Document>,
}

impl Index {
    /// Shadow saved props even when the user deletes the last one. Only
    /// component documents need tracking. PHP binding is lazy per edit.
    /// Returns the names of components whose consumers need diagnostics.
    pub fn set_open_props(
        &self,
        path: &str,
        source: Option<(&Tree, Arc<LineIndex>)>,
    ) -> HashSet<String> {
        let next = if let Some((tree, lines)) = source {
            let php = path.ends_with(".php");
            let relevant = if php {
                contains_any(tree.source(), &["AsTwigComponent", "AsLiveComponent"])
            } else {
                tree.source().contains("props")
                    && tree
                        .root()
                        .descendants()
                        .any(|node| node.kind() == swlsp_parser_twig::syntax::TWIG_PROPS)
            };
            if !relevant && !self.tracks_declarations(path) {
                return HashSet::new();
            }
            let props = if !relevant {
                Vec::new()
            } else if php {
                props_in_php(path, &tree.root())
            } else {
                props_in_twig_impl(path, &tree.root())
            };
            Some(Arc::new(OpenProps {
                tree: tree.clone(),
                lines,
                props,
                document: OnceLock::new(),
            }))
        } else {
            None
        };
        let mut catalog = lock(&self.catalog);
        if let Some(next) = next {
            let previous = catalog.open.insert(path.to_owned(), next.clone());
            if !path.ends_with(".php") && previous.is_some_and(|old| old.props == next.props) {
                // Still publish the new line index for navigation.
                return HashSet::new();
            }
        } else if catalog.open.remove(path).is_none() {
            return HashSet::new();
        }
        catalog.open_revision += 1;
        let affected = catalog.prop_sources.get(path).cloned().unwrap_or_default();
        for name in &affected {
            catalog.props.remove(name);
        }
        affected
    }

    fn tracks_declarations(&self, path: &str) -> bool {
        if lock(&self.catalog).open.contains_key(path) {
            return true;
        }
        // didOpen may arrive with all the saved declarations already removed.
        self.has_indexed_path(path)
            && self
                .records
                .get_values_by_path_view(path)
                .is_ok_and(|records| {
                    records
                        .iter()
                        .any(|record| !record.props.is_empty() || !record.declarations.is_empty())
                })
    }

    pub fn open_prop_lines(&self, path: &str) -> Option<Arc<LineIndex>> {
        lock(&self.catalog)
            .open
            .get(path)
            .map(|doc| doc.lines.clone())
    }

    /// Template and PHP props of the named component.
    pub fn props(&self, name: &str) -> Result<Vec<Prop>> {
        Ok(self.resolved_props(name)?.exposed.clone())
    }

    pub fn prop_inputs(&self, name: &str) -> Result<Arc<[PropInput]>> {
        Ok(self.resolved_props(name)?.inputs.clone())
    }

    fn resolved_props(&self, name: &str) -> Result<Arc<ResolvedProps>> {
        let view = self.catalog_view()?;
        {
            let catalog = lock(&self.catalog);
            if catalog.is_current(&view)
                && let Some(cached) = catalog.props.get(name)
            {
                return Ok(cached.clone());
            }
        }
        let components: Vec<_> = view.find(name).collect();
        if components.is_empty() {
            return Ok(Arc::default());
        }
        let mut template_paths = BTreeSet::new();
        let mut component_classes = HashSet::new();
        for component in &components {
            if !component.class.is_empty() {
                component_classes.insert(lowercase(&normalize_class(&component.class)));
            }
            template_paths.extend(self.template_files(component)?);
        }
        let paths = self.source_paths(&components, &template_paths);
        // Register every dependency before observing its open snapshot, so an
        // edit racing the first lookup also schedules the caller for refresh.
        let (open_revision, open) = {
            let mut catalog = lock(&self.catalog);
            let mut open = BTreeMap::new();
            let current = catalog.is_current(&view);
            for path in &paths {
                if current {
                    catalog
                        .prop_sources
                        .entry(path.clone())
                        .or_default()
                        .insert(name.to_owned());
                }
                if let Some(doc) = catalog.open.get(path) {
                    open.insert(path.clone(), doc.clone());
                }
            }
            (catalog.open_revision, open)
        };
        let indexed = self.indexed_props(paths, &template_paths, &component_classes, &open)?;
        let mut inputs = BTreeMap::new();
        if template_paths.len() == 1 {
            for prop in indexed.iter().filter(|prop| prop.class.is_empty()) {
                inputs.insert(
                    prop.name.clone(),
                    PropInput {
                        name: prop.name.clone(),
                        file: prop.file.clone(),
                        ty: parse_twig_annotation_type(&prop.ty).filter(|ty| !ty.is_unknown()),
                        required: prop.default_value.is_empty(),
                        template: true,
                    },
                );
            }
        }
        let mut result = self.php_props(&components, &open, &mut inputs);
        if component_classes.len() > 1 {
            inputs.clear();
        }
        for semantic in &mut result {
            let matched = indexed.iter().find(|prop| {
                !prop.class.is_empty()
                    && !prop.member.is_empty()
                    && eq_ignore_case(
                        &normalize_class(&prop.class),
                        &normalize_class(&semantic.class),
                    )
                    && eq_ignore_case(&prop.member, &semantic.member)
            });
            if let Some(prop) = matched {
                semantic.name = prop.name.clone();
                semantic.live |= prop.live;
                semantic.writable |= prop.writable;
            }
        }
        result.extend(indexed);
        let mut result = merge_props(result);
        sort_by_name_fold(&mut result, |prop| &prop.name);
        let result = Arc::new(ResolvedProps {
            exposed: result,
            inputs: inputs.into_values().collect(),
        });
        let mut catalog = lock(&self.catalog);
        if catalog.open_revision == open_revision && catalog.is_current(&view) {
            catalog.props.insert(name.to_owned(), result.clone());
        }
        Ok(result)
    }

    fn source_paths(
        &self,
        components: &[&Component],
        template_paths: &BTreeSet<String>,
    ) -> BTreeSet<String> {
        let mut paths = template_paths.clone();
        if let Some(php) = self.php() {
            for component in components {
                if !component.class.is_empty()
                    && let Some(owner) = php.find_class(&component.class)
                {
                    paths.insert(owner.path.to_string());
                }
            }
        }
        paths.extend(
            components
                .iter()
                .map(|c| c.file.clone())
                .filter(|p| !p.is_empty()),
        );
        paths
    }

    fn indexed_props(
        &self,
        paths: BTreeSet<String>,
        template_paths: &BTreeSet<String>,
        component_classes: &HashSet<String>,
        open: &BTreeMap<String, Arc<OpenProps>>,
    ) -> Result<Vec<Prop>> {
        let mut indexed = Vec::new();
        for path in paths {
            let mut collect = |props: &[Prop]| {
                indexed.extend(
                    props
                        .iter()
                        .filter(|prop| {
                            if prop.class.is_empty() {
                                template_paths.contains(&path)
                            } else {
                                component_classes
                                    .contains(&lowercase(&normalize_class(&prop.class)))
                            }
                        })
                        .cloned(),
                );
            };
            if let Some(doc) = open.get(&path) {
                collect(&doc.props);
            } else {
                for record in self.records.get_values_by_path_view(&path)?.iter() {
                    collect(&record.props);
                }
            }
        }
        Ok(indexed)
    }

    fn php_props(
        &self,
        components: &[&Component],
        open: &BTreeMap<String, Arc<OpenProps>>,
        inputs: &mut BTreeMap<String, PropInput>,
    ) -> Vec<Prop> {
        let Some(php) = self.php() else {
            return Vec::new();
        };
        let mut seen_classes = HashSet::new();
        let mut result = Vec::new();
        for component in components {
            let class = normalize_class(&component.class);
            if class.is_empty() || !seen_classes.insert(lowercase(&class)) {
                continue;
            }
            let mut snapshot = php.semantic_snapshot();
            if !open.is_empty()
                && let Some(owner) = php.find_class(&class)
                && let Some(live) = open.get(owner.path.as_str())
            {
                let document = live.document.get_or_init(|| {
                    php.bind_document(&owner.path, 0, &live.tree.root(), live.tree.source())
                });
                snapshot = snapshot.with_declarations(document);
            }
            let members = MemberResolver::new(&snapshot).all(&Type::named(&class, vec![]));
            collect_inputs(&members, inputs);
            for member in members {
                let symbol = member.symbol;
                let public = symbol.visibility == Visibility::Public;
                let (name, field, ty) = match symbol.kind {
                    SymbolKind::Property
                        if (component.expose_public_props && public)
                            || has_attribute(&symbol, EXPOSE_IN_TEMPLATE) =>
                    {
                        let name = symbol.name.trim_start_matches('$').to_owned();
                        (name.clone(), name, symbol.ty.to_string())
                    }
                    SymbolKind::Method if public && has_attribute(&symbol, EXPOSE_IN_TEMPLATE) => (
                        exposed_method_name(&symbol.name),
                        symbol.name.to_string(),
                        symbol.return_type.to_string(),
                    ),
                    _ => continue,
                };
                result.push(Prop {
                    member: field,
                    name,
                    ty,
                    file: symbol.path.to_string(),
                    class: class.clone(),
                    range: symbol.selection_range,
                    ..Prop::default()
                });
            }
        }
        result
    }
}

fn collect_inputs(
    members: &[swlsp_php_resolver::ResolvedMember],
    inputs: &mut BTreeMap<String, PropInput>,
) {
    let mut mount = None;
    for member in members {
        let symbol = &member.symbol;
        if symbol.kind == SymbolKind::Method
            && has_attribute(symbol, r"Symfony\UX\TwigComponent\Attribute\PreMount")
        {
            // A hook can supply, rename or convert arbitrary inputs.
            inputs.clear();
            return;
        }
        if symbol.visibility != Visibility::Public || symbol.flags.has(Flags::STATIC) {
            continue;
        }
        if symbol.kind == SymbolKind::Method && eq_ignore_case(&symbol.name, "mount") {
            mount = Some(symbol);
        }
        if symbol.kind != SymbolKind::Property
            || symbol.flags.has(Flags::READONLY)
            || (symbol.has_write_visibility && symbol.write_visibility != Visibility::Public)
        {
            continue;
        }
        let name = symbol.name.trim_start_matches('$').to_owned();
        inputs.insert(
            name.clone(),
            PropInput {
                name,
                file: symbol.path.to_string(),
                ty: Some(member.ty.clone()),
                required: false,
                template: false,
            },
        );
    }
    // Symfony consumes mount arguments before assigning properties.
    if let Some(method) = mount {
        for parameter in &method.parameters {
            let name = parameter.name.trim_start_matches('$').to_owned();
            inputs.insert(
                name.clone(),
                PropInput {
                    name,
                    file: method.path.to_string(),
                    ty: Some(parameter.ty.clone()),
                    required: !parameter.optional && !parameter.flags.has(Flags::VARIADIC),
                    template: false,
                },
            );
        }
    }
}

fn parse_twig_annotation_type(source: &str) -> Option<Type> {
    let mut source = source.trim();
    let mut list_depth = 0;
    while let Some(stripped) = source.strip_suffix("[]") {
        list_depth += 1;
        source = stripped.trim();
    }
    let mut value = swlsp_php_types::parse(source).ok()?;
    for _ in 0..list_depth {
        value = Type::list(value);
    }
    Some(swlsp_php_resolver::NameContext::new("").resolve_type(&value))
}
