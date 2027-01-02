//! Lenses naming the extensions that override the same Administration
//! component, and the same method, computed property or data field of it.
//!
//! Shopware chains the overrides of a component in the order the extensions
//! are loaded, which the source does not show. The last one to define a name
//! wins, also when the component itself does not have it, and only
//! `this.$super` runs what was there before. Hooks and watchers are left out,
//! since Vue runs all of them.

use std::sync::Arc;

use swlsp_admin::{
    AdminComponentIndexer, ComponentRegistrationKind, ScriptComponentOverrides, VueComponent,
    VueComponentMember, VueComponentMemberKind,
};
use swlsp_extension::ExtensionIndexer;
use swlsp_ide::codelens::{
    cancelled, line_range, lower_ext, overrides_title, related_lens, related_target, same_path,
    sort_related_code_lenses, unique_related_targets,
};
use swlsp_lsp::{CodeLensProvider, CodeLensRequest, Context, ProviderResult};
use swlsp_lsp_protocol::{self as protocol, Range};

use super::admin_component::registration_line;
use super::shared::{extension_name, protocol_range};

pub struct AdminMemberCollisionCodeLensProvider {
    components: Arc<AdminComponentIndexer>,
    extensions: Option<Arc<ExtensionIndexer>>,
}

impl AdminMemberCollisionCodeLensProvider {
    pub fn new(
        components: Arc<AdminComponentIndexer>,
        extensions: Option<Arc<ExtensionIndexer>>,
    ) -> Self {
        Self {
            components,
            extensions,
        }
    }

    /// The name of the extension owning `path`, unless it is `own`.
    fn other_extension(&self, own: &str, path: &str) -> ProviderResult<Option<String>> {
        let name = extension_name(self.extensions.as_deref(), path)?;
        Ok((!name.is_empty() && name != own).then_some(name))
    }

    fn component_lenses(
        &self,
        path: &str,
        own_extension: &str,
        overrides: &ScriptComponentOverrides,
        result: &mut Vec<protocol::CodeLens>,
    ) -> ProviderResult<()> {
        let registration = &overrides.registration;
        let is_override = registration.kind == ComponentRegistrationKind::Override;
        let mut others = Vec::new();
        for other in &overrides.others {
            if let Some(name) = self.other_extension(own_extension, &other.file_path)? {
                others.push((name, other));
            }
        }
        // The original already has a lens that opens its overrides.
        if is_override {
            let mut names: Vec<(bool, &str)> = Vec::new();
            let mut targets = Vec::new();
            for (name, other) in &others {
                names.push((true, name));
                targets.push(related_target(&other.file_path, i64::from(other.line)));
            }
            let mut native = Vec::new();
            for file in &overrides.native {
                if let Some(name) = self.other_extension(own_extension, file)? {
                    native.push(name);
                    targets.push(related_target(file, 1));
                }
            }
            names.extend(native.iter().map(|name| (true, name.as_str())));
            if !names.is_empty() {
                result.push(related_lens(
                    line_range(registration_line(registration, path)),
                    overrides_title("Also overridden", "$super", true, names),
                    unique_related_targets(targets),
                ));
            }
        }
        result.extend(
            registration
                .members
                .iter()
                .filter(|member| is_state(member) && same_path(&member.file_path, path))
                .filter_map(|member| member_lens(member, is_override, &others)),
        );
        Ok(())
    }
}

impl CodeLensProvider for AdminMemberCollisionCodeLensProvider {
    fn get_code_lenses(
        &self,
        ctx: &Context,
        request: &CodeLensRequest,
    ) -> ProviderResult<Vec<protocol::CodeLens>> {
        let uri = &request.params.text_document.uri;
        if !matches!(lower_ext(uri).as_str(), ".js" | ".ts" | ".vue") {
            return Ok(Vec::new());
        }
        let path = swlsp_uriutil::path(uri)?;
        let own_extension = extension_name(self.extensions.as_deref(), &path)?;
        let mut result = Vec::new();
        for overrides in self.components.get_component_overrides_for_script(&path)? {
            cancelled(ctx)?;
            self.component_lenses(&path, &own_extension, &overrides, &mut result)?;
        }
        sort_related_code_lenses(&mut result);
        Ok(result)
    }

    fn resolve_code_lens(
        &self,
        _ctx: &Context,
        lens: &protocol::CodeLens,
    ) -> ProviderResult<Option<protocol::CodeLens>> {
        Ok(Some(lens.clone()))
    }
}

/// Props and injected services are left out: the same name is the same value
/// there.
fn is_state(member: &VueComponentMember) -> bool {
    matches!(
        member.kind,
        VueComponentMemberKind::Data
            | VueComponentMemberKind::Computed
            | VueComponentMemberKind::Method
    )
}

fn member_lens(
    member: &VueComponentMember,
    is_override: bool,
    others: &[(String, &VueComponent)],
) -> Option<protocol::CodeLens> {
    let mut names = Vec::new();
    let mut targets = Vec::new();
    for (extension, component) in others {
        for other in &component.members {
            if other.name == member.name && is_state(other) {
                names.push((!other.skips_super, extension.as_str()));
                targets.push(related_target(&other.file_path, i64::from(other.line)));
            }
        }
    }
    if names.is_empty() {
        return None;
    }
    let (verb, own_calls) = if is_override {
        // The component itself may not have the member.
        ("Also defined", !member.skips_super)
    } else {
        ("Overridden", true)
    };
    Some(related_lens(
        member_range(member),
        overrides_title(verb, "$super", own_calls, names),
        unique_related_targets(targets),
    ))
}

/// Members taken from a store by a string have only a line.
fn member_range(member: &VueComponentMember) -> Range {
    if member.name_range.declaration {
        protocol_range(&member.name_range)
    } else {
        line_range(member.line.saturating_sub(1))
    }
}
