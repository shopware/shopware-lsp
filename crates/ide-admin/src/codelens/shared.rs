//! What the collision lenses share.

use swlsp_admin::AdminSourceRange;
use swlsp_extension::ExtensionIndexer;
use swlsp_lsp::ProviderResult;
use swlsp_lsp_protocol::{Position, Range};
use swlsp_uriutil::filepath;

/// The name of the extension owning `path`, empty outside Administration
/// sources.
pub(super) fn extension_name(
    extensions: Option<&ExtensionIndexer>,
    path: &str,
) -> ProviderResult<String> {
    if let Some(extensions) = extensions
        && let Some(extension) = extensions.find_extension_for_file(path)?
    {
        return Ok(extension.name);
    }
    Ok(extension_directory(path))
}

/// The directory name of an extension whose plugin class is not known.
fn extension_directory(path: &str) -> String {
    let path = filepath::to_slash(path);
    let Some((root, _)) = path.split_once("/Resources/app/administration/") else {
        return String::new();
    };
    let root = root.strip_suffix("/src").unwrap_or(root);
    root.rsplit('/').next().unwrap_or_default().to_owned()
}

pub(super) fn protocol_range(range: &AdminSourceRange) -> Range {
    Range {
        start: Position {
            line: range.start_line,
            character: range.start_character,
        },
        end: Position {
            line: range.end_line,
            character: range.end_character,
        },
    }
}
