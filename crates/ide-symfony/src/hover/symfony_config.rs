//! Hover for the options in YAML config files.

use std::sync::Arc;

use swlsp_lsp::{Context, HoverProvider, HoverRequest, ProviderResult};
use swlsp_lsp_protocol as protocol;
use swlsp_php::PhpIndex;
use swlsp_symfonyconfig::{Index, is_config_file, option_key_at, option_markdown};

use crate::hover::{markdown_hover, request_byte_range, request_uri};

pub struct SymfonyConfigHoverProvider {
    index: Arc<Index>,
    php: Option<PhpIndex>,
}

impl SymfonyConfigHoverProvider {
    pub fn new(index: Arc<Index>, php: Option<PhpIndex>) -> Self {
        Self { index, php }
    }
}

impl HoverProvider for SymfonyConfigHoverProvider {
    fn get_hover(
        &self,
        _ctx: &Context,
        request: &HoverRequest,
    ) -> ProviderResult<Option<protocol::Hover>> {
        if !is_config_file(request_uri(request)) {
            return Ok(None);
        }
        let Some((keys, range)) = request.node.as_ref().and_then(option_key_at) else {
            return Ok(None);
        };
        let Some(Some(root)) = keys.first() else {
            return Ok(None);
        };
        let options = self.index.options(root)?;
        let Some(found) = options.find(&keys) else {
            return Ok(None);
        };
        let option = found.option;
        let mut text = format!("`{}` · {}", option.path.join("."), option.kind.as_str());
        let description = option_markdown(option, &option.yaml_values(self.php.as_ref()));
        if !description.is_empty() {
            text.push_str("\n\n");
            text.push_str(&description);
        }
        if !found.root.class.is_empty() {
            text.push_str(&format!("\n\n*{}*", found.root.class));
        }
        Ok(Some(markdown_hover(
            text,
            request_byte_range(request, Some(range)),
        )))
    }
}
