//! The same immutable Markdown bytes back skill manifests and MCP resources.
//! Only these files are published. A URI is never resolved against the project.
use std::sync::LazyLock;

use rmcp::ErrorData;
use rmcp::model::{
    PaginatedRequestParams, Resource, Skill, SkillFrontmatter, SkillResource, SkillResources,
};
use swlsp_parser_yaml::{parse, query};

use super::McpServer;

const SOURCES: &[&str] = &[
    include_str!("../../cli/skills/shopware-store-review/SKILL.md"),
    include_str!("../../cli/skills/shopware-release-review/SKILL.md"),
    include_str!("../../cli/skills/shopware-lifecycle-review/SKILL.md"),
    include_str!("../../cli/skills/shopware-data-access-review/SKILL.md"),
    include_str!("../../cli/skills/shopware-failure-review/SKILL.md"),
    include_str!("../../cli/skills/shopware-security-review/SKILL.md"),
    include_str!("../../cli/skills/shopware-cart-review/SKILL.md"),
    include_str!("../../cli/skills/shopware-storefront-review/SKILL.md"),
    include_str!("../../cli/skills/shopware-administration-review/SKILL.md"),
    include_str!("../../cli/skills/shopware-route-decorator-migration/SKILL.md"),
];

pub(super) struct EmbeddedSkill {
    pub manifest: Skill,
    /// The Markdown after the frontmatter.
    pub body: &'static str,
    pub text: &'static str,
}

impl EmbeddedSkill {
    fn from_markdown(text: &'static str) -> Result<Self, String> {
        let (yaml, body) = text
            .strip_prefix("---\n")
            .and_then(|body| body.split_once("\n---\n"))
            .ok_or("missing skill frontmatter")?;
        let frontmatter: SkillFrontmatter = query::decode(&parse(yaml).root())
            .map_err(|error| format!("decode skill frontmatter: {error}"))?;
        let uri = format!("skill://{}/SKILL.md", frontmatter.name);
        let file = SkillResource::from_bytes(&uri, text.as_bytes());
        Ok(Self {
            manifest: Skill::new(uri, frontmatter, SkillResources::Files(vec![file])),
            body: body.trim_start(),
            text,
        })
    }

    pub fn resource(&self) -> Resource {
        let meta = &self.manifest.frontmatter;
        Resource::new(&self.manifest.uri, &meta.name)
            .with_description(&meta.description)
            .with_mime_type("text/markdown")
            .with_size(self.text.len() as u64)
    }
}

impl McpServer {
    pub(super) fn skills(
        &self,
        request: Option<PaginatedRequestParams>,
    ) -> Result<&'static [EmbeddedSkill], ErrorData> {
        // Both listings fit on one page and never issue a cursor.
        if request.and_then(|params| params.cursor).is_some() {
            return Err(ErrorData::invalid_params("unknown cursor", None));
        }
        if self.runtime.inactive.is_some() {
            return Ok(&[]);
        }
        static SKILLS: LazyLock<Result<Vec<EmbeddedSkill>, String>> = LazyLock::new(|| {
            SOURCES
                .iter()
                .copied()
                .map(EmbeddedSkill::from_markdown)
                .collect()
        });
        SKILLS
            .as_deref()
            .map_err(|error| ErrorData::internal_error(error.clone(), None))
    }

    pub(super) fn skill(&self, uri: &str) -> Result<Option<&'static EmbeddedSkill>, ErrorData> {
        Ok(self
            .skills(None)?
            .iter()
            .find(|skill| skill.manifest.uri == uri))
    }
}
