//! Compare explicit route permissions to concrete grants of the extension.
//! An incomplete registry cannot prove that an unknown privilege is invalid.
//! Only suggest a unique, closely related grant of the same operation.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use swlsp_admin::{AdminComponentIndexer, AdminPrivilegeKind};
use swlsp_language::LanguageId;
use swlsp_lsp::{BoxError, Context, InspectionScope, InspectionSpec, Problem, TextDocument};
use swlsp_lsp_protocol::DiagnosticSeverity;
use swlsp_parser_php::{query as php, syntax::*};
use swlsp_php_resolver::NameContext;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};

use crate::diagnostics::{ProjectAnalysis, SummaryHandle, inputs};

const CODE: &str = "admin.privilege.route-mismatch";
pub(crate) struct RoutePrivilege(pub Option<Arc<AdminComponentIndexer>>);

#[derive(Default)]
pub(crate) struct Grants {
    known: HashSet<String>,
    local: HashMap<PathBuf, BTreeSet<String>>,
}

impl Grants {
    fn suggestion(&self, path: &Path, permission: &str) -> Option<&str> {
        if self.known.contains(permission) || permission.len() > 255 {
            return None;
        }
        let (entity, action) = permission.split_once(':')?;
        let (prefix, rest) = entity.split_once('_')?;
        if prefix.len() < 2 || rest.is_empty() {
            return None;
        }
        let local = path.ancestors().find_map(|dir| self.local.get(dir))?;
        let mut matches = local.iter().filter(|candidate| {
            let Some((other, verb)) = candidate.split_once(':') else {
                return false;
            };
            other.len() <= 255
                && verb == action
                && other
                    .split_once('_')
                    .is_some_and(|(other_prefix, _)| other_prefix == prefix)
                && (one_more_segment(other, entity)
                    || one_more_segment(entity, other)
                    || strsim::levenshtein(entity, other) == 1)
        });
        let best = matches.next()?;
        matches.next().is_none().then_some(best)
    }
}

/// A grant for `acme_data_profile` is nearby for `acme_data`. Grants for
/// related entities such as `acme_data_profile_translation` are further away.
fn one_more_segment(long: &str, short: &str) -> bool {
    long.rsplit_once('_')
        .is_some_and(|(base, suffix)| base == short && !suffix.is_empty())
}

impl ProjectAnalysis for RoutePrivilege {
    type Summary = Grants;
    const INSPECTION: InspectionSpec = InspectionSpec {
        id: "shopware.admin.route_privilege",
        description: "A route names an unknown ACL permission close to a permission granted by this extension’s Administration roles.",
        domain: "administration",
        scope: InspectionScope::Framework,
        languages: &[LanguageId::Php],
        source: "shopware-lsp",
        codes: &[CODE],
    };

    fn revision(&self) -> u64 {
        inputs(&self.0)
    }

    fn summarize(&self, ctx: &Context) -> Result<Grants, BoxError> {
        let mut summary = Grants::default();
        let Some(index) = &self.0 else {
            return Ok(summary);
        };
        for grant in index.get_all_privileges()? {
            ctx.check()?;
            if grant.kind != AdminPrivilegeKind::Permission {
                continue;
            }
            summary.known.insert(grant.name.clone());
            if let Some(root) = Path::new(&grant.file_path)
                .ancestors()
                .find(|p| p.ends_with("Resources/app/administration/src"))
                .and_then(|p| p.ancestors().nth(4))
            {
                summary
                    .local
                    .entry(root.to_path_buf())
                    .or_default()
                    .insert(grant.name);
            }
        }
        Ok(summary)
    }

    fn analyze(
        &self,
        ctx: &Context,
        document: &Arc<TextDocument>,
        summary: &SummaryHandle<'_, Self>,
    ) -> Result<Vec<Problem>, BoxError> {
        if self.0.is_none()
            || document.language != Some(LanguageId::Php)
            || !document.source().contains("_acl")
        {
            return Ok(Vec::new());
        }
        let (Some(root), Ok(path)) = (document.root(), swlsp_uriutil::path(&document.uri)) else {
            return Ok(Vec::new());
        };
        let mut names = NameContext::new(&php::namespace(&root));
        php::visit(&root, &[PHP_USE_DECLARATION], |declaration| {
            names.add_use_declaration(&declaration.text_string());
            true
        });
        let mut problems = Vec::new();
        for attribute in php::nodes(&root, &[PHP_ATTRIBUTE]) {
            ctx.check()?;
            let name = names.resolve_class(&php::attribute_name(&attribute));
            if !matches!(
                name.trim_start_matches('\\'),
                r"Symfony\Component\Routing\Attribute\Route"
                    | r"Symfony\Component\Routing\Annotation\Route"
            ) {
                continue;
            }
            let Some(acl) = acl_default(&attribute) else {
                continue;
            };
            let grants = summary.get()?;
            for item in php::array_items(&acl) {
                let Some(value) = php::array_item_value(&item).filter(|v| v.kind() == PHP_STRING)
                else {
                    continue;
                };
                let permission = php::string_value(&value);
                if let Some(nearby) = grants.suggestion(Path::new(&path), &permission) {
                    problems.push(Problem {
                        id: CODE.into(),
                        source: "shopware-lsp".into(),
                        severity: Some(DiagnosticSeverity::WARNING),
                        range: value.range_trimmed_trivia(),
                        message: format!(
                            "No indexed role grants {permission:?}. Did you mean {nearby:?}?"
                        ),
                        payload: Some(
                            serde_json::json!({"permission": permission, "nearby": nearby}),
                        ),
                        ..Problem::default()
                    });
                }
            }
        }
        Ok(problems)
    }
}

fn acl_default(route: &SyntaxNode) -> Option<SyntaxNode> {
    let mut positional = 0;
    let defaults = php::arguments(route).into_iter().find_map(|argument| {
        let name = php::argument_name(&argument);
        let matches = if !name.is_empty() {
            swlsp_textutil::eq_ignore_case(&name, "defaults")
        } else {
            let hit = positional == 4;
            positional += 1;
            hit
        };
        if !matches {
            return None;
        }
        let mut skip_named = argument.kind() == PHP_NAMED_ARGUMENT;
        argument.children().find(|child| {
            if skip_named && child.kind() == PHP_NAME {
                skip_named = false;
                return false;
            }
            true
        })
    })?;
    php::array_items(&defaults).into_iter().find_map(|item| {
        let key = php::array_item_key(&item)?;
        if key.kind() != PHP_STRING || php::string_value(&key) != "_acl" {
            return None;
        }
        php::array_item_value(&item).filter(|v| v.kind() == PHP_ARRAY)
    })
}

#[cfg(test)]
mod tests {
    use super::super::test_fixture::Fixture;
    use super::*;
    use crate::diagnostics::{Project, test_support::check_problems};

    #[test]
    fn avoids_ambiguous_suggestions_and_known_external_permissions() {
        let mut grants = Grants::default();
        let root = PathBuf::from("extension/src");
        let path = root.join("Controller.php");
        grants
            .local
            .insert(root.clone(), BTreeSet::from(["acme_data:read".into()]));
        assert_eq!(
            grants.suggestion(&path, "acme_dta:read"),
            Some("acme_data:read")
        );
        grants.known.insert("acme_dta:read".into());
        assert_eq!(grants.suggestion(&path, "acme_dta:read"), None);
        grants
            .local
            .entry(root)
            .or_default()
            .insert("acme_date:read".into());
        assert_eq!(grants.suggestion(&path, "acme_dat:read"), None);
    }

    #[test]
    fn compares_only_local_grants_and_reacts_to_live_changes() {
        let fixture = Fixture::new();
        let file = fixture.path("src/Resources/app/administration/src/acl/index.js");
        let uri = swlsp_uriutil::file_uri(&fixture.path("src/Controller.php"));
        let roles = "Shopware.Service('privileges').addPrivilegeMappingEntry({key:'acme', roles:{ viewer:{ privileges:['acme_data_profile:read', 'acme_data_profile_translation:read', 'acme_data_profile_rule:read'] } } });";
        let fixture_php = r"<?php
use Symfony\Component\Routing\Attribute\Route as Action;
class Controller {
    #[Action(path: '/api/data', defaults: ['_acl'=>[{|admin.privilege.route-mismatch:'acme_data:read'|}, 'acme_data:update', 'other_data:read', 'product:read', self::DYNAMIC]])]
    public function get() {}
}";
        let plain = fixture_php
            .replace("{|admin.privilege.route-mismatch:", "")
            .replace("|}", "");
        let analysis = Project::new(RoutePrivilege(Some(fixture.indexer.clone())));
        check_problems(&analysis, &uri, &plain);
        fixture.index(&file, roles);
        let (_, found) = check_problems(&analysis, &uri, fixture_php);
        assert!(found[0].message.contains("acme_data_profile:read"));
        let other = swlsp_uriutil::file_uri(&fixture.path("other/src/Controller.php"));
        check_problems(&analysis, &other, &plain);
        fixture.update_live(&file, &roles.replace("data_profile", "data"));
        check_problems(&analysis, &uri, &plain);
    }
}
