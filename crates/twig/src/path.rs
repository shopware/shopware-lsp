//! Template names and loader roots.

/// The compiled storefront asset directory Shopware's
/// `TwigLoaderConfigCompilerPass` registers as an extra path of the owning
/// bundle's Twig namespace, alongside `Resources/views`.
const STOREFRONT_DIST_MARKER: &str = "/Resources/app/storefront/dist/";

/// The directories a Twig loader is pointed at. Anything below one of them is
/// addressable as a template.
const TEMPLATE_ROOT_MARKERS: [&str; 3] =
    ["/Resources/views/", "/templates/", STOREFRONT_DIST_MARKER];

pub const VERSION_COMMENT_PREFIX: &str = "shopware-block:";

/// ScriptTwigLoader only sees includes belonging to the executing app. Keep
/// these lookup keys out of the Symfony loader's public template catalog.
pub(crate) const SCRIPT_PREFIX: &str = "script://";

fn normalized_script_app(app: &str) -> String {
    swlsp_uriutil::filepath::normalized_key(app)
}

fn valid_script_relative(relative: &str) -> bool {
    !relative.is_empty()
        && !relative.contains('\\')
        && !relative.starts_with('/')
        && relative
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

pub(crate) fn script_file_key(path: &str) -> Option<String> {
    let cleaned = clean(path);
    let (app, relative) = swlsp_appscript::script_path(&cleaned)?;
    let app = normalized_script_app(app);
    Some(format!("{SCRIPT_PREFIX}{app}/Resources/scripts/{relative}"))
}

/// Script lookup keys are private to the app, never portable Twig names.
pub(crate) fn template_keys(path: &str) -> Vec<String> {
    script_file_key(path).map_or_else(|| template_names(path), |key| vec![key])
}

pub(crate) fn script_template_key(path: &str, template: &str) -> Option<String> {
    let cleaned = clean(path);
    let (app, current) = swlsp_appscript::script_path(&cleaned)?;
    if (!template.starts_with("include/") && template != current)
        || !valid_script_relative(template)
    {
        return None;
    }
    let app = normalized_script_app(app);
    Some(format!("{SCRIPT_PREFIX}{app}/Resources/scripts/{template}"))
}

pub(crate) fn script_include_prefix(path: &str) -> Option<String> {
    let cleaned = clean(path);
    let (app, _) = swlsp_appscript::script_path(&cleaned)?;
    let app = normalized_script_app(app);
    Some(format!("{SCRIPT_PREFIX}{app}/Resources/scripts/include/"))
}

pub(crate) fn script_display_name(key: &str) -> Option<&str> {
    swlsp_appscript::script_path(key.strip_prefix(SCRIPT_PREFIX)?).map(|(_, name)| name)
}

/// The name that can be written in an import. An include cannot be moved
/// across app roots and remain visible to callers in the previous app.
pub fn script_include_name(from: &str, target: &str) -> Option<String> {
    let from = clean(from);
    let target = clean(target);
    let (app, _) = swlsp_appscript::script_path(&from)?;
    let (owner, name) = swlsp_appscript::script_path(&target)?;
    (same_path(owner, app) && name.starts_with("include/")).then(|| name.to_owned())
}

/// `path` with the host separator replaced by `/` on Windows; borrowed when
/// already using slash separators.
pub(crate) use swlsp_uriutil::filepath::to_slash_cow as to_slash;

/// The namespace-relative name of a file below a bundle's storefront dist
/// root, without the bundle namespace itself.
pub(crate) fn storefront_dist_relative(normalized: &str) -> Option<&str> {
    let index = normalized.rfind(STOREFRONT_DIST_MARKER)?;
    Some(&normalized[index + STOREFRONT_DIST_MARKER.len()..])
}

/// Whether a directory is a storefront dist root or sits below one. The
/// scanner skips every `dist` directory, so the Twig indexer uses this to
/// reopen only the dist roots a loader serves.
pub fn is_storefront_dist_directory(directory: &str) -> bool {
    let normalized = to_slash(directory);
    normalized.ends_with(STOREFRONT_DIST_MARKER.trim_end_matches('/'))
        || normalized.contains(STOREFRONT_DIST_MARKER)
}

/// Whether a file lives under a template root while carrying an extension
/// other than `.twig`. Twig loaders serve whatever sits below their paths, so
/// whether a template exists must not depend on it being parseable Twig.
pub fn is_template_asset_path(template_path: &str) -> bool {
    let normalized = to_slash(template_path);
    let extension = ext(&normalized);
    // An extension-less entry is a directory, a symlink to one, or a tooling
    // file; reading one as a template fails the whole index run.
    if extension.is_empty()
        || extension.eq_ignore_ascii_case(".twig")
        || base(&normalized).starts_with('.')
        || is_excluded_twig_path(&normalized)
    {
        return false;
    }
    TEMPLATE_ROOT_MARKERS
        .iter()
        .any(|marker| normalized.contains(marker))
}

pub fn convert_to_relative_path(twig_path: &str) -> String {
    let normalized = to_slash(twig_path);
    if let Some(relative) = storefront_dist_relative(&normalized) {
        if relative.is_empty() {
            return String::new();
        }
        let bundle = bundle_name_by_path(&normalized);
        if !bundle.is_empty() && bundle != "unknown" {
            return format!("@{bundle}/{relative}");
        }
        return String::new();
    }

    if let Some(index) = normalized.find("Resources/views") {
        let rest = &normalized[index..];
        let rest = rest.strip_prefix("Resources/views").unwrap_or(rest);
        let path = rest.strip_prefix('/').unwrap_or(rest);
        if path.is_empty() {
            return String::new();
        }
        return format!("@Storefront/{path}");
    }

    // Files below no loader root have no portable template name.
    if is_absolute_path(&normalized) {
        return String::new();
    }
    let path = normalized.strip_prefix('/').unwrap_or(&normalized);
    if path.is_empty() {
        return String::new();
    }
    format!("@Storefront/{path}")
}

fn is_absolute_path(normalized: &str) -> bool {
    if normalized.starts_with('/') {
        return true;
    }
    let bytes = normalized.as_bytes();
    bytes.len() >= 3 && bytes[1] == b':' && bytes[2] == b'/' && bytes[0].is_ascii_alphabetic()
}

/// Whether a file uses Twig syntax without being a template the Symfony
/// loader can resolve: administration sources, migration fixtures, and
/// phpDocumentor's own templates.
pub fn is_excluded_twig_path(template_path: &str) -> bool {
    let normalized = to_slash(template_path);
    normalized.contains("Resources/app/administration")
        || normalized.contains("Migration/Fixtures")
        || normalized.contains(".phpdoc/template")
}

/// `name` without a leading `@Bundle/`.
pub(crate) fn without_bundle(name: &str) -> &str {
    match name.strip_prefix('@') {
        Some(rest) => rest.split_once('/').map_or(name, |(_, path)| path),
        None => name,
    }
}

/// The portable names by which Twig can address a file: Shopware's
/// `@Storefront` convention, standard Symfony `templates/` paths and bundle
/// namespaces.
pub fn template_names(twig_path: &str) -> Vec<String> {
    template_names_with_bundle(twig_path, None)
}

pub(crate) fn template_names_with_bundle(twig_path: &str, namespace: Option<&str>) -> Vec<String> {
    let normalized = to_slash(twig_path);
    if swlsp_appscript::script_path(&normalized).is_some() {
        return Vec::new();
    }
    let mut names: Vec<String> = Vec::new();
    fn push(names: &mut Vec<String>, name: &str) {
        let name = name.strip_prefix('/').unwrap_or(name);
        if !name.is_empty() && !names.iter().any(|existing| existing == name) {
            names.push(name.to_owned());
        }
    }
    macro_rules! add {
        ($name:expr) => {
            push(&mut names, $name)
        };
    }

    // The dist root is registered only under its bundle namespace.
    if let Some(relative) = storefront_dist_relative(&normalized) {
        if !relative.is_empty() {
            let bundle = namespace
                .map(str::to_owned)
                .unwrap_or_else(|| bundle_name_by_path(&normalized));
            if !bundle.is_empty() && bundle != "unknown" {
                add!(&format!("@{bundle}/{relative}"));
            }
        }
        return names;
    }

    let marker = "/Resources/views/";
    if let Some(index) = normalized.rfind(marker) {
        let relative = &normalized[index + marker.len()..];
        add!(relative);
        add!(&convert_to_relative_path(&normalized));
        let bundle = namespace
            .map(str::to_owned)
            .unwrap_or_else(|| bundle_name_by_path(&normalized));
        if !bundle.is_empty() && bundle != "unknown" {
            add!(&format!("@{bundle}/{relative}"));
            add!(&legacy_bundle_template_name(&bundle, relative));
        }
    }
    let marker = "/templates/";
    if let Some(index) = normalized.rfind(marker) {
        add!(&normalized[index + marker.len()..]);
    }
    if names.is_empty() {
        add!(&convert_to_relative_path(&normalized));
    }
    names
}

pub(crate) fn legacy_bundle_template_name(bundle: &str, relative: &str) -> String {
    let relative = relative.strip_prefix('/').unwrap_or(relative);
    let directory = dir(relative);
    let file = base(relative);
    if directory == "." || directory.is_empty() {
        return format!("{bundle}::{file}");
    }
    format!("{bundle}:{directory}:{file}")
}

pub(crate) fn bundle_name_by_path(twig_path: &str) -> String {
    let normalized = to_slash(twig_path);
    for marker in ["/Resources/views/", STOREFRONT_DIST_MARKER] {
        if let Some(index) = normalized.find(marker) {
            return bundle_name_for_root(&normalized[..index]);
        }
    }
    "unknown".to_owned()
}

/// Path-only storage key and fallback when no bundle class is available.
pub(crate) fn bundle_name_for_root(root: &str) -> String {
    let possible = root.trim_matches('/');
    let name = if base(possible) == "src" {
        base(&dir(possible)).to_owned()
    } else {
        base(possible).to_owned()
    };
    package_bundle_namespace(&name).unwrap_or(name)
}

/// `web-profiler-bundle` → `WebProfiler`; `None` for anything that is not a
/// kebab-case `*-bundle` package directory.
fn package_bundle_namespace(directory: &str) -> Option<String> {
    let stem = directory.strip_suffix("-bundle")?;
    if stem.is_empty()
        || !stem
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        return None;
    }
    let mut namespace = String::with_capacity(stem.len());
    for part in stem.split('-').filter(|part| !part.is_empty()) {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            namespace.push(first.to_ascii_uppercase());
            namespace.push_str(chars.as_str());
        }
    }
    (!namespace.is_empty()).then_some(namespace)
}

pub fn is_storefront_template(uri: &str) -> bool {
    let uri = to_slash(uri);
    uri.contains("/src/Storefront/Resources/views/storefront/")
        || uri.contains("/vendor/shopware/storefront/Resources/views/storefront/")
}

pub fn is_upstream_template(uri: &str) -> bool {
    let normalized = to_slash(uri);
    is_storefront_template(uri)
        || normalized.contains("/vendor/") && normalized.contains("/Resources/views/")
}

pub fn format_version_comment(hash: &str, version: &str) -> String {
    let mut comment = format!("{{# {VERSION_COMMENT_PREFIX} {hash}");
    let version = version.trim();
    if !version.is_empty() {
        comment.push('@');
        comment.push_str(version);
    }
    comment.push_str(" #}\n");
    comment
}

// --- Lexical helpers ---

/// The extension of the last element including its dot; empty without one.
pub(crate) use swlsp_uriutil::filepath::ext;

/// The last element, ignoring trailing separators; `.` for an empty path and
/// the separator for the root.
pub(crate) use swlsp_uriutil::filepath::base_name as base;

/// The cleaned directory part with slash separators; `.` without one.
pub(crate) fn dir(path: &str) -> String {
    let directory = swlsp_uriutil::filepath::dir(path);
    if cfg!(windows) {
        swlsp_uriutil::filepath::to_slash(&directory)
    } else {
        directory
    }
}

/// The shortest lexically equivalent path with slash separators: `.` and empty
/// elements dropped, `..` resolved where possible; `.` for an empty result.
pub(crate) fn clean(path: &str) -> String {
    let cleaned = swlsp_uriutil::filepath::clean_cow(path);
    match swlsp_uriutil::filepath::to_slash_cow(&cleaned) {
        std::borrow::Cow::Borrowed(_) => cleaned.into_owned(),
        std::borrow::Cow::Owned(slashed) => slashed,
    }
}

pub use swlsp_uriutil::filepath::same_path;
