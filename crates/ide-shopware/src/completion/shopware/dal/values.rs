//! One renderer for DAL choices in writer payloads and equality filters.
//! A quoted edit replaces only the contents, a vacant slot needs delimiters.
use super::{item, protocol_range, text_edit};
use crate::dal_criteria::Catalog;
use swlsp_language::LanguageId;
use swlsp_lsp::{CompletionRequest, Context};
use swlsp_lsp_protocol::{CompletionItem, CompletionItemKind};
use swlsp_shopware_dal::{Definition, Field, WriteChoice, WriteType};
use swlsp_syntax::{TextRange, TextSize};
use swlsp_twig::{HashValueCompletion, HashValueKind};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Writer,
    Scalar,
    // A vacant equalsAny argument needs a list around the selected value.
    List,
    // A pipe-separated Twig argument needs only the current component.
    Pipe,
}

pub(super) struct Edit {
    pub range: TextRange,
    pub quote: Option<(char, bool)>,
    pub mode: Mode,
}

impl Edit {
    pub fn twig(pos: &HashValueCompletion, mode: Mode) -> Self {
        let quote = match pos.kind {
            HashValueKind::Quoted { quote, closed } => Some((quote, closed)),
            _ => None,
        };
        Self {
            range: pos.range,
            quote,
            mode,
        }
    }

    pub fn twig_filter(
        pos: &HashValueCompletion,
        source: &str,
        cursor: u32,
        many: bool,
    ) -> Option<Self> {
        let mut edit = Self::twig(pos, Mode::Scalar);
        if many && !pos.array_item {
            if edit.quote.is_some() {
                let range = edit.range;
                let text = source.get(usize::from(range.start())..usize::from(range.end()))?;
                if text.contains('\\') {
                    return None;
                }
                let index = usize::from(TextSize::from(cursor) - range.start());
                let start = text.get(..index)?.rfind('|').map_or(0, |i| i + 1);
                let end = text
                    .get(index..)?
                    .find('|')
                    .map_or(text.len(), |i| index + i);
                edit.range = TextRange::new(
                    range.start() + TextSize::of(text.get(..start)?),
                    range.start() + TextSize::of(text.get(..end)?),
                );
                edit.mode = Mode::Pipe;
            } else {
                edit.mode = Mode::List;
            }
        }
        Some(edit)
    }

    pub fn items(
        &self,
        ctx: &Context,
        request: &CompletionRequest,
        catalog: &Catalog,
        owner: &Definition,
        field: &Field,
    ) -> Option<Vec<CompletionItem>> {
        let range = protocol_range(self.range, request.line_index()?);
        if range.start.line != range.end.line {
            return None;
        }
        let detail = format!("{}.{} · {}", owner.name, field.name, field.type_);
        let mut items = Vec::new();
        let mut add = |label: &str, mut text: String, kind| {
            let mut suggestion = item(label, kind, &detail);
            suggestion.sort_text = format!("0_{label}");
            if self.mode == Mode::List {
                text = format!("[{text}]");
            }
            if let Some((quote, false)) = self.quote {
                text.push(quote);
            }
            suggestion.text_edit = Some(text_edit(range, text));
            items.push(suggestion);
        };
        if self.quote.is_none() && field.write_type() == Some(WriteType::Boolean) {
            for label in ["true", "false"] {
                add(label, label.to_owned(), CompletionItemKind::VALUE);
            }
        } else {
            let options = field.write_options.as_deref()?;
            for choice in catalog.options.resolve(ctx, options).values {
                if ctx.is_cancelled() {
                    return None;
                }
                let (label, text) = match choice {
                    WriteChoice::String(label) => {
                        let Some(text) = self.string_edit(&label, request.language) else {
                            continue;
                        };
                        (label, text)
                    }
                    WriteChoice::Float(value) => (value.clone(), value),
                    WriteChoice::Integer(number)
                        if self.mode != Mode::Writer || self.quote.is_none() =>
                    {
                        let value = number.to_string();
                        (value.clone(), value)
                    }
                    _ => continue,
                };
                if self.mode == Mode::Pipe && (label == "0" || label.contains('|')) {
                    continue;
                }
                add(&label, text, CompletionItemKind::ENUM_MEMBER);
            }
            items.sort_by(|a, b| a.label.cmp(&b.label));
            items.dedup_by(|a, b| a.label == b.label);
        }
        Some(items)
    }

    fn string_edit(&self, value: &str, language: Option<LanguageId>) -> Option<String> {
        if value.is_empty() || value.contains(['\r', '\n']) {
            return None;
        }
        let quote = self.quote.map_or('\'', |q| q.0);
        if (language == Some(LanguageId::Twig) && quote == '"' && value.contains("#{"))
            || (language == Some(LanguageId::Php) && quote == '"' && value.contains('$'))
            || (quote == '`' && value.contains('$'))
        {
            return None;
        }
        let text = value
            .replace('\\', "\\\\")
            .replace(quote, &format!("\\{quote}"));
        if self.quote.is_some() {
            Some(text)
        } else {
            Some(format!("'{text}'"))
        }
    }
}
