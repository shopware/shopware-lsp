//! Hover for `$refs` and `$super`.

use std::fmt::Write as _;

use swlsp_admin::{RefAccess, VueComponent, VueComponentMember, javascript_super_member_at};
use swlsp_parser_js::query as jsquery;
use swlsp_syntax::SyntaxNode;

use super::{AdminHoverProvider, HoverResult, sections_hover};

impl AdminHoverProvider {
    pub(crate) fn ref_hover(&self, owners: &[VueComponent], access: &RefAccess) -> HoverResult {
        let mut sections: Vec<String> = Vec::new();
        let (RefAccess::Ref(name) | RefAccess::Member(name, _)) = access;
        for owner in owners {
            for resolved in self.index.resolve_template_ref(owner, name)? {
                let reference = &resolved.reference;
                let section = match access {
                    RefAccess::Ref(_) => {
                        let array = if reference.repeated {
                            "\n\nAn array, because it is set inside a `v-for`."
                        } else {
                            ""
                        };
                        format!(
                            "**ref** `{name}`: `<{}>`{array}\n\nSet in `{}:{}`.",
                            reference.tag,
                            self.make_relative_path(&reference.file_path),
                            reference.line
                        )
                    }
                    RefAccess::Member(_, member) => {
                        let Some(member) = resolved
                            .members()
                            .into_iter()
                            .find(|found| found.name == *member)
                        else {
                            continue;
                        };
                        self.instance_member_section(&member, &reference.tag)
                    }
                };
                if !sections.contains(&section) {
                    sections.push(section);
                }
            }
        }
        Ok(sections_hover(sections))
    }

    /// The hover of a name passed to `this.$super`; `None` anywhere else.
    pub(crate) fn super_member_hover(&self, uri: &str, node: &SyntaxNode) -> Option<HoverResult> {
        let name = javascript_super_member_at(node)?;
        let path = swlsp_uriutil::path(uri).ok()?;
        let members = match self.index.super_members_at(&path, &name) {
            Ok(members) => members?,
            Err(error) => return Some(Err(error.into())),
        };
        let member = members.member(&jsquery::string_value(&name))?;
        Some(Ok(sections_hover(vec![
            self.instance_member_section(member, &members.component),
        ])))
    }

    fn instance_member_section(&self, member: &VueComponentMember, component: &str) -> String {
        let mut value = format!("**{}** `{}`", member.kind.as_str(), member.name);
        if !member.type_.is_empty() {
            let _ = write!(value, ": `{}`", member.type_);
        }
        let _ = write!(value, "\n\nMember of `{component}`.");
        if !member.deprecated.is_empty() {
            let _ = write!(value, "\n\n**Deprecated:** {}", member.deprecated);
        }
        if !member.file_path.is_empty() {
            let _ = write!(
                value,
                "\n\nDefined in `{}`.",
                self.make_relative_path(&member.file_path)
            );
        }
        value
    }
}
