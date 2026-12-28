//! The route configuration that makes Shopware load the attributes of a
//! plugin's routes and controllers.

use swlsp_rewrite::{Builder, DocumentPlan};
use swlsp_shopware_entityschema::PluginContext;
use swlsp_uriutil::{file_uri, filepath};

use super::configurations;
use crate::scaffold::shopware::{GeneratedFile, generated};
use crate::scaffold::{Result, errorf, paths, snake_case};

/// A class with routes, and the files that are loaded along with it.
pub(super) struct Import {
    pub kind: &'static str,
    pub file: String,
    pub pattern: &'static str,
}

pub(super) enum Change {
    /// The configuration covers every class already.
    None,
    Create(GeneratedFile),
    Edit(Box<DocumentPlan>),
}

pub(super) fn plan(plugin: &PluginContext, imports: &[Import]) -> Result<Change> {
    let config = paths::join(&[&plugin.source_root, "Resources", "config"]);
    let existing = configurations(&config, "routes");
    let path = paths::join(&[&config, "routes.yaml"]);
    let current = existing
        .iter()
        .find(|(candidate, _)| *candidate == path)
        .map(|(_, source)| source.as_str());
    let mut entries: Vec<String> = Vec::new();
    for import in imports {
        if existing
            .iter()
            .any(|(path, source)| covers(&paths::dir(path), source, &import.file))
        {
            continue;
        }
        entries.push(entry(plugin, import, current.unwrap_or_default())?);
    }
    if entries.is_empty() {
        return Ok(Change::None);
    }
    let addition = entries.join("\n");
    let Some(current) = current else {
        return Ok(Change::Create(generated(path, addition)));
    };
    let separator = match current {
        "" => "",
        source if source.ends_with('\n') => "\n",
        _ => "\n\n",
    };
    let mut builder = Builder::new(current);
    builder.insert(current.len() as u32, format!("{separator}{addition}"))?;
    let edits = builder.finish()?;
    Ok(Change::Edit(Box::new(DocumentPlan::new(
        file_uri(&path),
        None,
        current,
        edits,
    ))))
}

fn entry(plugin: &PluginContext, import: &Import, current: &str) -> Result<String> {
    let relative = paths::rel(&plugin.source_root, &paths::dir(&import.file))
        .map_err(|error| errorf!("{error}"))?;
    let relative = paths::to_slash(&relative);
    // The first directory below the sources holds the other classes of the
    // same sort.
    let top = relative.split('/').next().unwrap_or_default();
    let class = plugin.plugin_class.rsplit('\\').next().unwrap_or_default();
    let base = format!("{}_{}", snake_case(class), import.kind);
    let taken = |key: &str| {
        current
            .lines()
            .any(|line| line.trim_end().strip_suffix(':') == Some(key))
    };
    let key = std::iter::once(base.clone())
        .chain((2..).map(|number| format!("{base}_{number}")))
        .find(|key| !taken(key))
        .unwrap_or(base);
    Ok(format!(
        "{key}:\n  resource: '../../{top}/{}'\n  type: attribute\n",
        import.pattern
    ))
}

/// Whether a configuration in `directory` imports `file`. Resources are
/// relative paths in every format.
fn covers(directory: &str, source: &str, file: &str) -> bool {
    source
        .lines()
        .filter(|line| {
            let line = line.trim_start();
            !["#", "//", "*", "/*", "<!--"]
                .iter()
                .any(|comment| line.starts_with(comment))
        })
        .flat_map(|line| line.split(|c: char| c.is_whitespace() || matches!(c, '\'' | '"')))
        .filter(|token| token.starts_with('.'))
        .any(|token| {
            let resource = paths::to_slash(&filepath::join(&[directory, token]));
            let file = paths::to_slash(file);
            if resource.contains('*') {
                swlsp_pathmatch::ant(&resource, &file)
            } else {
                file == resource
                    || file
                        .strip_prefix(resource.trim_end_matches('/'))
                        .is_some_and(|rest| rest.starts_with('/'))
            }
        })
}
