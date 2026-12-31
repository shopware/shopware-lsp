//! Application container resolution on AdminComponentIndexer.

use crate::indexer_components::{read_lock, write_lock};
use crate::*;

impl AdminComponentIndexer {
    /// Composes all ambient declarations for a Shopware container, merging
    /// TypeScript declaration-merged interfaces.
    pub fn resolve_application_container(
        &self,
        container_name: &str,
        _context_path: &str,
    ) -> IndexResult<VueTypeShape> {
        let Some(container) = application_container_named(container_name) else {
            return Ok(VueTypeShape::default());
        };
        let mut result = VueTypeShape {
            type_: container.interface_name.clone(),
            complete: true,
            ..Default::default()
        };
        let live_files = self.live_type_file_overlays(&[]);
        let files = self.all_admin_type_files(&live_files)?;
        let mut declarations = 0;
        let mut seen_declarations = HashSet::new();
        for file in &files {
            let path = filepath::clean(&file.file_path);
            if path == "." {
                continue;
            }
            for (declaration_index, declaration) in file.declarations.iter().enumerate() {
                if declaration.name != container.interface_name || !declaration.interface {
                    continue;
                }
                if !seen_declarations.insert(format!("{path}\x00{declaration_index}")) {
                    continue;
                }
                declarations += 1;
                let mut overlay_declarations = vec![declaration.clone()];
                for (other_index, other) in file.declarations.iter().enumerate() {
                    if other_index == declaration_index || other.name == container.interface_name {
                        continue;
                    }
                    overlay_declarations.push(other.clone());
                }
                let shape = self.resolve_vue_type(
                    &container.interface_name,
                    &file.file_path,
                    &[AdminTypeFile {
                        file_path: file.file_path.clone(),
                        imports: file.imports.clone(),
                        declarations: overlay_declarations,
                    }],
                )?;
                result.members = merge_twig_vue_members(&result.members, &shape.members);
                result.complete = result.complete && shape.complete;
            }
        }
        if declarations == 0 {
            result.complete = false;
            result.members = application_container_base_members(container_name);
        }
        // Runtime registrations supplement projects which have not augmented
        // ServiceContainer; typed declarations remain authoritative.
        if container_name == "service" {
            for service in self.get_all_services()? {
                result.members = merge_twig_vue_members(
                    &result.members,
                    &[TwigVueMember {
                        name: service.name.clone(),
                        type_: service.implementation_name.clone(),
                        definition_path: service.file_path.clone(),
                        definition_line: service.line,
                        ..Default::default()
                    }],
                );
            }
            // Plugins can register services at runtime.
            result.complete = false;
        }
        result
            .members
            .sort_by(|left, right| left.name.cmp(&right.name));
        Ok(result)
    }
}

pub(crate) fn application_container_base_members(container_name: &str) -> Vec<TwigVueMember> {
    let member = |name: &str, type_: String| TwigVueMember {
        name: name.to_owned(),
        type_,
        ..Default::default()
    };
    vec![
        member(
            "$decorator",
            "(name: string, decorator: Function) => unknown".to_owned(),
        ),
        member("$list", format!("() => (keyof {container_name})[]")),
        member("$register", "(object: unknown) => unknown".to_owned()),
    ]
}

impl AdminComponentIndexer {
    /// The type of the service `name` with the file it is written in: what a
    /// `ServiceContainer` interface declares, or else what is registered.
    pub(crate) fn service_type(
        &self,
        name: &str,
    ) -> IndexResult<Option<ResolvedVueExpressionType>> {
        let epoch = {
            let cache = read_lock(&self.effective_cache);
            if let Some(known) = cache.services.get(name) {
                return Ok(known.clone());
            }
            cache.epoch
        };
        let result = self.find_service_type(name)?;
        let mut cache = write_lock(&self.effective_cache);
        if cache.epoch == epoch {
            cache.services.insert(name.to_owned(), result.clone());
        }
        Ok(result)
    }

    fn find_service_type(&self, name: &str) -> IndexResult<Option<ResolvedVueExpressionType>> {
        let mut candidates: Vec<(String, String)> = Vec::new();
        let live_files = self.live_type_file_overlays(&[]);
        for file in &self.all_admin_type_files(&live_files)? {
            for declaration in &file.declarations {
                if declaration.name != "ServiceContainer" || !declaration.interface {
                    continue;
                }
                let declared = declaration
                    .members
                    .iter()
                    .find(|member| member.name == name);
                if let Some(member) = declared {
                    candidates.push((member.type_.clone(), file.file_path.clone()));
                }
            }
        }
        for service in self.get_service(name)? {
            candidates.push((service.implementation_name, service.file_path));
        }
        // `$TSFixMe` and classes from packages say nothing, and plugins
        // declare only the part of a service they use.
        let mut result = None;
        let mut known = 0;
        for (type_, context_path) in candidates {
            if type_.is_empty() {
                continue;
            }
            let members = self
                .resolve_vue_type(&type_, &context_path, &[])?
                .members
                .len();
            if members > known {
                known = members;
                result = Some(ResolvedVueExpressionType {
                    type_,
                    context_path,
                    ..Default::default()
                });
            }
        }
        Ok(result)
    }
}
