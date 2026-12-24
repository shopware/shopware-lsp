use std::collections::{HashMap, HashSet};

use swlsp_indexer::Result;

use super::{Facade, HookServices, Index};

/// App root and name as used by ScriptTwigLoader, given a slash-separated path.
pub fn script_path(path: &str) -> Option<(&str, &str)> {
    if !path.ends_with(".twig") {
        return None;
    }
    path.rsplit_once("/Resources/scripts/")
}

/// A relative name scoped to the owning app’s script directory.
pub fn valid_script_relative(relative: &str) -> bool {
    !relative.is_empty()
        && !relative.contains('\\')
        && !relative.starts_with('/')
        && relative
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

/// The hook directory below Resources/scripts, or the stem of a direct script.
pub fn script_hook_name(path: &str) -> Option<String> {
    let normalized;
    let path = if path.contains('\\') {
        normalized = path.replace('\\', "/");
        &normalized
    } else {
        path
    };
    let (_, relative) = script_path(path)?;
    let name = relative.split_once('/').map_or_else(
        || relative.strip_suffix(".twig").unwrap_or_default(),
        |(name, _)| name,
    );
    (!name.is_empty()).then(|| name.to_owned())
}

impl Index {
    pub fn services_for_hook(&self, name: &str) -> Result<HookServices> {
        self.services_for_block(name, None)
    }

    /// Exact hooks take precedence over parameterized endpoint names. An
    /// interface hook executes a different function hook for each Twig block.
    pub fn services_for_block(&self, name: &str, block: Option<&str>) -> Result<HookServices> {
        self.services_for_blocks(name, block.as_slice())
    }

    /// Enclosing Twig blocks in innermost-first order. A nested block
    /// inherits the nearest enclosing function declared by the interface.
    pub fn services_for_blocks(
        &self,
        name: &str,
        blocks: &[impl AsRef<str>],
    ) -> Result<HookServices> {
        let hooks = self.hooks()?;
        let mut matched: Vec<_> = hooks
            .iter()
            .filter(|h| !name.is_empty() && h.name == name)
            .collect();
        if matched.is_empty() {
            matched.extend(hooks.iter().filter(|h| matches_endpoint(&h.name, name)));
        }
        if matched.is_empty() {
            return Ok(HookServices::default());
        }
        let by_class: HashMap<_, _> = hooks.iter().map(|h| (h.class.as_str(), h)).collect();
        let mut selected = Vec::new();
        for hook in matched {
            if hook.functions.is_empty() {
                selected.push(hook);
            } else {
                for block in blocks {
                    let before = selected.len();
                    selected.extend(
                        hook.functions
                            .iter()
                            .filter_map(|c| by_class.get(c.as_str()).copied())
                            .filter(|function| function.function_name == block.as_ref()),
                    );
                    if selected.len() != before {
                        break;
                    }
                }
            }
        }
        if selected.is_empty() {
            return Ok(HookServices::default());
        }
        let facades = self.facades()?;
        let factories: HashMap<_, _> = facades.iter().map(|f| (f.class.as_str(), f)).collect();
        let mut result = HookServices {
            found: true,
            hook: match selected.as_slice() {
                [hook] => Some((*hook).clone()),
                _ => None,
            },
            ..Default::default()
        };
        let mut visited = HashSet::new();
        for hook in selected {
            let mut current = Some(hook);
            while let Some(hook) = current {
                if !visited.insert(&hook.class) {
                    break;
                }
                for factory in hook.service_factories.iter().rev() {
                    if let Some(facade) = resolve_factory(factory, &factories) {
                        result.services.entry(facade.name.clone()).or_insert(facade);
                    }
                }
                current = by_class.get(hook.parent.as_str()).copied();
            }
        }
        for facade in facades.iter().filter(|f| f.default && !f.name.is_empty()) {
            result
                .services
                .entry(facade.name.clone())
                .or_insert_with(|| facade.clone());
        }
        Ok(result)
    }
}

fn matches_endpoint(pattern: &str, name: &str) -> bool {
    let Some((prefix, suffix)) = pattern.split_once("{hook}") else {
        return false;
    };
    !prefix.is_empty()
        && name.starts_with(prefix)
        && name.ends_with(suffix)
        && name.len() > prefix.len() + suffix.len()
}

// Inherited getName() selects the service key, but factory() can be overridden.
fn resolve_factory(class: &str, factories: &HashMap<&str, &Facade>) -> Option<Facade> {
    let mut current = *factories.get(class)?;
    let mut result = current.clone();
    for _ in 0..factories.len() {
        if !current.name.is_empty() {
            result.name.clone_from(&current.name);
            return Some(result);
        }
        current = *factories.get(current.parent.as_str())?;
    }
    None
}
