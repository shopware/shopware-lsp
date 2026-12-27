//! Skills the user can start as a prompt. A prompt sends the skill's own
//! Markdown, so clients without the Skills extension get the same guide.
use rmcp::ErrorData;
use rmcp::model::{
    GetPromptRequestParams, GetPromptResult, PaginatedRequestParams, Prompt, PromptArgument,
    PromptMessage, Role,
};
use serde_json::Value;

use super::McpServer;
use super::skills::EmbeddedSkill;

/// A prompt named after the skill it sends.
struct SkillPrompt {
    skill: &'static str,
    title: &'static str,
    /// What to do with the guide, followed by the scope.
    task: &'static str,
}

const PROMPTS: &[SkillPrompt] = &[SkillPrompt {
    skill: "shopware-route-decorator-migration",
    title: "Replace route decorators with extension events",
    task: "Migrate the decorators of core Store API routes to extension events",
}];

const PATH: &str = "path";

impl SkillPrompt {
    fn embedded(&self, server: &McpServer) -> Result<Option<&'static EmbeddedSkill>, ErrorData> {
        server.skill(&format!("skill://{}/SKILL.md", self.skill))
    }
}

impl McpServer {
    pub(super) fn prompts(
        &self,
        request: Option<PaginatedRequestParams>,
    ) -> Result<Vec<Prompt>, ErrorData> {
        if request.and_then(|params| params.cursor).is_some() {
            return Err(ErrorData::invalid_params("unknown cursor", None));
        }
        let mut prompts = Vec::new();
        for prompt in PROMPTS {
            // An inactive workspace has no skills and so no prompts.
            let Some(skill) = prompt.embedded(self)? else {
                continue;
            };
            let path = PromptArgument::new(PATH)
                .with_description(
                    "Plugin directory or file to migrate, for example custom/plugins/Example. \
                     Leave it out for all plugins in the workspace.",
                )
                .with_required(false);
            prompts.push(
                Prompt::new(
                    prompt.skill,
                    Some(&skill.manifest.frontmatter.description),
                    Some(vec![path]),
                )
                .with_title(prompt.title),
            );
        }
        Ok(prompts)
    }

    pub(super) fn prompt(
        &self,
        request: &GetPromptRequestParams,
    ) -> Result<GetPromptResult, ErrorData> {
        let unknown = || ErrorData::invalid_params("unknown prompt", None);
        let prompt = PROMPTS
            .iter()
            .find(|prompt| prompt.skill == request.name)
            .ok_or_else(unknown)?;
        let skill = prompt.embedded(self)?.ok_or_else(unknown)?;
        let mut path = "";
        for (name, value) in request.arguments.iter().flatten() {
            match value {
                Value::String(value) if name == PATH => path = value.trim(),
                _ => {
                    return Err(ErrorData::invalid_params(
                        format!("invalid prompt argument {name:?}"),
                        None,
                    ));
                }
            }
        }
        let scope = if path.is_empty() {
            "of the plugins in this workspace".to_owned()
        } else {
            format!("in {path:?}")
        };
        let text = format!(
            "{} {scope}. Follow this guide:\n\n{}",
            prompt.task, skill.body
        );
        Ok(
            GetPromptResult::new(vec![PromptMessage::new_text(Role::User, text)])
                .with_description(prompt.title),
        )
    }
}
