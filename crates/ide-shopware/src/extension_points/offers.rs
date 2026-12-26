//! Titles of code actions, remembered while the indexes stay the same. An
//! editor asks for code actions on every cursor movement.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use swlsp_lsp::{BoxError, Context};

/// How many targets are remembered per workspace revision.
const REMEMBERED: usize = 256;

#[derive(Default)]
struct Titles<R> {
    revision: R,
    targets: HashMap<String, Option<String>>,
}

#[derive(Default)]
pub(crate) struct Offers<R>(Mutex<Titles<R>>);

impl<R: PartialEq + Default> Offers<R> {
    /// What to call `target`; `None` when nothing can be offered for it.
    pub(crate) fn title(
        &self,
        ctx: &Context,
        revision: R,
        target: &str,
        find: impl FnOnce() -> Result<Option<String>, BoxError>,
    ) -> Option<String> {
        {
            let mut titles = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            if titles.revision != revision || titles.targets.len() >= REMEMBERED {
                *titles = Titles {
                    revision,
                    targets: HashMap::new(),
                };
            }
            if let Some(title) = titles.targets.get(target) {
                return title.clone();
            }
        }
        let title = match find() {
            Ok(title) => title,
            // An interrupted lookup says nothing about the target.
            Err(_) if ctx.is_cancelled() => return None,
            Err(_) => None,
        };
        let mut titles = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        titles.targets.insert(target.to_owned(), title.clone());
        title
    }
}
