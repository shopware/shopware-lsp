//! Global class completion qualification and import planning.

use std::collections::HashMap;
use std::sync::OnceLock;

use swlsp_lsp::CompletionRequest;
use swlsp_lsp_protocol::TextEdit;
use swlsp_parser_php::query;
use swlsp_parser_php::syntax::{
    PHP_USE_DECLARATION, TK_BACKSLASH, TK_COMMA, TK_IDENTIFIER, TK_KEYWORD, TK_OPEN_BRACE,
};
use swlsp_php_project::Model;
use swlsp_php_resolver::{ImportKind, parse_use_declaration};
use swlsp_php_rewrite::ImportPosition;
use swlsp_php_semantic::{Document, Flags, Symbol};
use swlsp_syntax::{SyntaxNode, TextRange, TextSize};
use swlsp_textutil::{eq_ignore_case, lowercase};

use crate::helpers::{previous_token, range_from_text};

#[derive(Debug, Default)]
pub(crate) struct ClassCompletionPlan {
    pub(crate) qualifier: String,
    pub(crate) imported: bool,
    pub(crate) edit: Option<TextEdit>,
}

pub(crate) struct GlobalCompletionContext<'a> {
    request: Option<&'a CompletionRequest>,
    project: Option<&'a Model>,
    namespace: String,
    prefix: String,
    pub(crate) replacement: TextRange,
    pub(crate) explicitly_scoped: bool,
    imports_by_target: HashMap<String, String>,
    imports_by_alias: HashMap<String, String>,
    local_classes: HashMap<String, String>,
    import_position: Option<ImportPosition>,
    /// The cursor stands at the name a `use` declaration imports.
    use_position: Option<UsePosition>,
    /// The Composer ownership of namespaces and the package of the current
    /// document, built on first use: sorting asks for every candidate.
    packages: OnceLock<PackageProximity>,
}

impl<'a> GlobalCompletionContext<'a> {
    pub(crate) fn new(
        request: Option<&'a CompletionRequest>,
        document: Option<&Document>,
        project: Option<&'a Model>,
        offset: u32,
    ) -> Self {
        let mut context = GlobalCompletionContext {
            request,
            project,
            namespace: String::new(),
            prefix: String::new(),
            replacement: TextRange::default(),
            explicitly_scoped: false,
            imports_by_target: HashMap::new(),
            imports_by_alias: HashMap::new(),
            local_classes: HashMap::new(),
            import_position: None,
            use_position: None,
            packages: OnceLock::new(),
        };
        if let Some(document) = document {
            context.namespace = document.namespace.to_string();
            if let Some(scope) = document.scope_at(offset) {
                context.namespace = scope.namespace.to_string();
            }
            for symbol in &document.symbols {
                if !symbol.is_class_like() || !symbol.container.is_empty() {
                    continue;
                }
                context.local_classes.insert(
                    lowercase(&symbol.name),
                    symbol
                        .fully_qualified
                        .strip_prefix('\\')
                        .unwrap_or(&symbol.fully_qualified)
                        .to_owned(),
                );
            }
        }
        let Some(request) = request else {
            return context;
        };
        (
            context.prefix,
            context.replacement,
            context.explicitly_scoped,
        ) = completion_prefix(request.source().as_bytes(), offset);
        let Some(root) = &request.root else {
            return context;
        };
        context.use_position = UsePosition::at(root, context.replacement.start().into());
        context.import_position = Some(ImportPosition::new(root, offset));
        for declaration in &query::use_declarations(root) {
            for imported in parse_use_declaration(&declaration.text().to_string()) {
                if imported.kind != ImportKind::Class {
                    continue;
                }
                let target = imported.target.trim_matches('\\').to_owned();
                context
                    .imports_by_target
                    .insert(lowercase(&target), imported.alias.clone());
                context
                    .imports_by_alias
                    .insert(lowercase(&imported.alias), target);
            }
        }
        context
    }

    /// How to write the class at the cursor. `None` when the group of a
    /// `use` declaration cannot contain it.
    pub(crate) fn class_plan(&self, symbol: &Symbol) -> Option<ClassCompletionPlan> {
        let Some(position) = &self.use_position else {
            return Some(self.reference_plan(symbol));
        };
        Some(ClassCompletionPlan {
            qualifier: position.imported_name(&symbol.fully_qualified)?.to_owned(),
            ..ClassCompletionPlan::default()
        })
    }

    fn reference_plan(&self, symbol: &Symbol) -> ClassCompletionPlan {
        let fqn = symbol.fully_qualified.trim_matches('\\');
        let short = if symbol.name.is_empty() {
            short_name(fqn).to_owned()
        } else {
            symbol.name.to_string()
        };
        let qualified = || ClassCompletionPlan {
            qualifier: format!("\\{fqn}"),
            ..ClassCompletionPlan::default()
        };
        if self.explicitly_scoped {
            return qualified();
        }
        if let Some(alias) = self.imports_by_target.get(&lowercase(fqn))
            && !alias.is_empty()
        {
            return ClassCompletionPlan {
                qualifier: alias.clone(),
                imported: true,
                edit: None,
            };
        }
        let namespace = namespace_name(fqn);
        if eq_ignore_case(namespace, &self.namespace) {
            return ClassCompletionPlan {
                qualifier: short,
                ..ClassCompletionPlan::default()
            };
        }
        // PHP looks up a bare name in the current namespace only. Shopware
        // writes global classes with a backslash instead of importing them.
        if namespace.is_empty() {
            return qualified();
        }
        if let Some(target) = self.imports_by_alias.get(&lowercase(&short))
            && !eq_ignore_case(target, fqn)
        {
            return qualified();
        }
        if let Some(target) = self.local_classes.get(&lowercase(&short))
            && !eq_ignore_case(target, fqn)
        {
            return qualified();
        }
        let Some(request) = self.request else {
            return qualified();
        };
        let (Some(line_index), Some(position)) = (request.line_index(), self.import_position)
        else {
            return qualified();
        };
        let range = range_from_text(
            line_index,
            TextRange::empty(TextSize::from(position.offset)),
        );
        ClassCompletionPlan {
            qualifier: short,
            imported: false,
            edit: Some(TextEdit::new(range, position.declaration(fqn))),
        }
    }

    pub(crate) fn sort_text(&self, symbol: &Symbol, imported: bool) -> String {
        let name = if symbol.name.is_empty() {
            short_name(&symbol.fully_qualified)
        } else {
            &symbol.name
        };
        let matched = completion_match(&self.prefix, name, &symbol.fully_qualified);
        let symbol_namespace = namespace_name(&symbol.fully_qualified);
        let relation = if eq_ignore_case(symbol_namespace, &self.namespace) {
            0
        } else if imported {
            1
        } else if self
            .packages
            .get_or_init(|| PackageProximity::new(self.project, &self.namespace))
            .contains(&symbol.fully_qualified)
        {
            2
        } else {
            3
        };
        let deprecated = u8::from(symbol.flags.has(Flags::DEPRECATED));
        format!(
            "10-{matched}-{relation}-{deprecated}-{}",
            lowercase(&symbol.fully_qualified)
        )
    }

    /// Ranks a builtin type like a class of the current namespace.
    pub(crate) fn builtin_sort_text(&self, name: &str) -> String {
        let matched = completion_match(&self.prefix, name, name);
        format!("10-{matched}-0-0-{name}")
    }
}

pub(crate) fn completion_prefix(source: &[u8], offset: u32) -> (String, TextRange, bool) {
    let position = (offset as usize).min(source.len());
    let mut start = position;
    while start > 0 && completion_name_byte(source[start - 1]) {
        start -= 1;
    }
    let raw = String::from_utf8_lossy(&source[start..position]).into_owned();
    let explicit = raw.contains('\\');
    let mut prefix = raw.strip_prefix('\\').unwrap_or(&raw);
    if let Some(separator) = prefix.rfind('\\') {
        prefix = &prefix[separator + 1..];
    }
    (
        prefix.to_owned(),
        TextRange::new(TextSize::from(start as u32), TextSize::from(offset)),
        explicit,
    )
}

fn completion_name_byte(value: u8) -> bool {
    value == b'\\' || value == b'_' || value >= 0x80 || value.is_ascii_alphanumeric()
}

/// A name being typed in a `use` declaration.
struct UsePosition {
    /// What precedes the braces of a group, with the last backslash. Empty
    /// outside a group.
    group: String,
}

impl UsePosition {
    /// `name_start` is where the name being typed begins. An unfinished
    /// declaration contains the code after it, so only the tokens before the
    /// name tell whether the cursor stands at an import.
    fn at(root: &SyntaxNode, name_start: u32) -> Option<Self> {
        let previous = previous_token(root, name_start)?;
        let after_keyword =
            previous.kind() == TK_KEYWORD && !previous.text().eq_ignore_ascii_case("as");
        if !after_keyword && !matches!(previous.kind(), TK_COMMA | TK_OPEN_BRACE) {
            return None;
        }
        let declaration = previous
            .parent()
            .filter(|parent| parent.kind() == PHP_USE_DECLARATION)?;
        let mut name = String::new();
        let mut group = None;
        for token in declaration
            .children_with_tokens()
            .filter_map(|child| child.into_token())
            .take_while(|token| u32::from(token.text_range().start()) < name_start)
        {
            match token.kind() {
                kind if kind.is_trivia() => {}
                TK_IDENTIFIER | TK_BACKSLASH => name.push_str(token.text()),
                TK_COMMA => name.clear(),
                TK_OPEN_BRACE if group.is_none() => group = Some(std::mem::take(&mut name)),
                TK_KEYWORD
                    if ["use", "function", "const", "as"]
                        .iter()
                        .any(|keyword| token.text().eq_ignore_ascii_case(keyword)) => {}
                _ => return None,
            }
        }
        Some(Self {
            group: group
                .unwrap_or_default()
                .trim_start_matches('\\')
                .to_owned(),
        })
    }

    /// How the declaration names the class, without a leading backslash.
    fn imported_name<'a>(&self, class: &'a str) -> Option<&'a str> {
        let class = class.trim_matches('\\');
        let start = class.get(..self.group.len())?;
        eq_ignore_case(start, &self.group).then(|| &class[start.len()..])
    }
}

fn completion_match(prefix: &str, name: &str, fully_qualified: &str) -> u8 {
    if prefix.is_empty() {
        return 3;
    }
    let prefix = lowercase(prefix);
    let name = lowercase(name);
    let fully_qualified = lowercase(
        fully_qualified
            .strip_prefix('\\')
            .unwrap_or(fully_qualified),
    );
    if prefix == name || prefix == fully_qualified {
        0
    } else if name.starts_with(&prefix) {
        1
    } else if name.contains(&prefix) || fully_qualified.contains(&prefix) {
        2
    } else {
        3
    }
}

/// Tells the classes of the package a namespace belongs to from others.
pub(crate) struct PackageProximity {
    packages: Packages,
    namespace: String,
    current: String,
}

impl PackageProximity {
    pub(crate) fn new(project: Option<&Model>, namespace: &str) -> Self {
        let packages = Packages::of(project);
        let current = packages
            .package(&format!("{namespace}\\_CurrentDocument"))
            .into_owned();
        Self {
            packages,
            namespace: namespace.to_owned(),
            current,
        }
    }

    /// Whether `fully_qualified` belongs to the Composer package of the
    /// namespace; without Composer ownership, whether both share the first
    /// namespace segment.
    pub(crate) fn contains(&self, fully_qualified: &str) -> bool {
        let package = self.packages.package(fully_qualified);
        if !package.is_empty() && !self.current.is_empty() {
            return eq_ignore_case(&package, &self.current);
        }
        same_namespace_package(
            namespace_name(fully_qualified),
            self.namespace.trim_matches('\\'),
        )
    }
}

/// Which Composer package owns a namespace, by PSR-4 prefix. Completion
/// ranks every global class by it, so the prefixes are hashed once instead
/// of being compared against each candidate.
pub(crate) struct Packages {
    /// Lowercased prefix without surrounding backslashes → package name
    /// (`@root` for the project itself).
    by_prefix: HashMap<String, String>,
    /// The model, for names or prefixes outside ASCII: their case folding
    /// is not plain lowercasing.
    fallback: Option<Model>,
}

impl Packages {
    pub(crate) fn of(model: Option<&Model>) -> Self {
        let mut by_prefix = HashMap::new();
        let Some(model) = model else {
            return Packages {
                by_prefix,
                fallback: None,
            };
        };
        let root = model.psr4.keys().map(|prefix| (prefix, "@root"));
        let dependencies = model.dependencies.iter().flat_map(|dependency| {
            dependency
                .psr4
                .keys()
                .map(|prefix| (prefix, dependency.name.as_str()))
        });
        let mut ascii = true;
        // The first owner of a prefix wins, as in `completion_package`.
        for (prefix, package) in root.chain(dependencies) {
            let prefix = prefix.trim_matches('\\');
            ascii &= prefix.is_ascii();
            if !prefix.is_empty() {
                by_prefix
                    .entry(prefix.to_ascii_lowercase())
                    .or_insert_with(|| package.to_owned());
            }
        }
        Packages {
            by_prefix,
            fallback: (!ascii).then(|| model.clone()),
        }
    }

    /// The package owning `fully_qualified`: the longest prefix that ends
    /// at a namespace boundary. Empty when no package claims it.
    pub(crate) fn package(&self, fully_qualified: &str) -> std::borrow::Cow<'_, str> {
        let name = fully_qualified.trim_matches('\\');
        if self.fallback.is_some() || !name.is_ascii() {
            return completion_package(self.fallback.as_ref(), name).into();
        }
        let name = name.to_ascii_lowercase();
        let mut end = name.len();
        loop {
            if let Some(package) = self.by_prefix.get(&name[..end]) {
                return package.as_str().into();
            }
            match name[..end].rfind('\\') {
                Some(separator) => end = separator,
                None => return "".into(),
            }
        }
    }
}

pub(crate) fn namespace_name(name: &str) -> &str {
    let name = name.trim_matches('\\');
    name.rfind('\\').map_or("", |separator| &name[..separator])
}

pub(crate) fn short_name(name: &str) -> &str {
    let name = name.trim_matches('\\');
    name.rfind('\\')
        .map_or(name, |separator| &name[separator + 1..])
}

fn same_namespace_package(left: &str, right: &str) -> bool {
    let left = left.split('\\').next().unwrap_or("");
    let right = right.split('\\').next().unwrap_or("");
    !left.is_empty() && !right.is_empty() && eq_ignore_case(left, right)
}

pub(crate) fn completion_package(model: Option<&Model>, fully_qualified: &str) -> String {
    let Some(model) = model else {
        return String::new();
    };
    let name = fully_qualified.trim_matches('\\');
    let mut best_length = 0;
    let mut best_package = String::new();
    for prefix in model.psr4.keys() {
        let prefix = prefix.trim_matches('\\');
        if prefix.len() > best_length && namespace_has_prefix(name, prefix) {
            best_length = prefix.len();
            best_package = "@root".to_owned();
        }
    }
    for dependency in &model.dependencies {
        for prefix in dependency.psr4.keys() {
            let prefix = prefix.trim_matches('\\');
            if prefix.len() > best_length && namespace_has_prefix(name, prefix) {
                best_length = prefix.len();
                best_package = dependency.name.clone();
            }
        }
    }
    best_package
}

fn namespace_has_prefix(name: &str, prefix: &str) -> bool {
    if prefix.is_empty() || name.len() < prefix.len() {
        return false;
    }
    let (Some(head), Some(rest)) = (name.get(..prefix.len()), name.get(prefix.len()..)) else {
        return false;
    };
    eq_ignore_case(head, prefix) && (rest.is_empty() || rest.starts_with('\\'))
}
