//! Writing the listener that replaces a provider.

use swlsp_parser_php::query as phpquery;
use swlsp_parser_php::syntax::{
    PHP_CLASS_CONST_DECLARATION, PHP_METHOD_DECLARATION, PHP_PROPERTY_DECLARATION, TK_BLOCK_COMMENT,
};
use swlsp_php_rewrite::Editor;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange, TextSize};

use super::arrays::{Entry, Group, compact};
use super::provider::{Op, Provider, contains_name};
use super::{COOKIE_EVENT, COOKIE_PROVIDER_INTERFACE};

const COOKIE_ENTRY: &str = "Shopware\\Core\\Content\\Cookie\\Struct\\CookieEntry";
const COOKIE_ENTRY_COLLECTION: &str =
    "Shopware\\Core\\Content\\Cookie\\Struct\\CookieEntryCollection";
const COOKIE_GROUP: &str = "Shopware\\Core\\Content\\Cookie\\Struct\\CookieGroup";
const AS_EVENT_LISTENER: &str = "Symfony\\Component\\EventDispatcher\\Attribute\\AsEventListener";

type Result<T> = std::result::Result<T, swlsp_lsp::BoxError>;

/// Plans the edits that turn `provider` into a listener.
pub(crate) fn rewrite_provider(
    editor: &mut Editor,
    provider: &Provider,
    source: &str,
    interface_name: &str,
) -> Result<()> {
    let event = editor.class_reference(COOKIE_EVENT)?;
    // Imports are added in the order they are asked for.
    let mut classes = Vec::new();
    struct_classes(&provider.ops, &mut classes);
    classes.sort_unstable();
    classes.dedup();
    for class in classes {
        editor.class_reference(class)?;
    }
    let mut writer = Writer::new(editor, provider);
    let mut lines = Vec::new();
    writer.ops(&provider.ops, 0, &mut lines)?;
    let indent = Indent::of(source, &provider.method);
    let mut body = String::new();
    for (depth, line) in &lines {
        if !line.is_empty() {
            body.push_str(&indent.member);
            body.push_str(&indent.unit.repeat(depth + 1));
            body.push_str(line);
        }
        body.push('\n');
    }
    let method = format!(
        "public function __invoke({event} ${}): void\n{indent}{{\n{body}{indent}}}",
        writer.event,
        indent = indent.member,
    );
    editor.replace_range(owned_range(&provider.method), method)?;

    if !editor.remove_implements(&provider.class, interface_name)? {
        return Err(format!("the class no longer implements {COOKIE_PROVIDER_INTERFACE}").into());
    }
    if let Some(attribute) = provider.decorator_attribute() {
        let listener = editor.class_reference(AS_EVENT_LISTENER)?;
        editor.replace_range(attribute.range_trimmed_trivia(), listener)?;
    }
    let mut removed = provider.inlined.clone();
    let constructor_goes = rewrite_constructor(editor, provider, source)?;
    if constructor_goes {
        removed.push(provider.constructor.clone());
    }
    if provider.assignment.is_some() {
        removed.extend(
            phpquery::properties(&provider.class)
                .into_iter()
                .filter(|property| {
                    phpquery::property_variables(property)
                        .iter()
                        .any(|variable| phpquery::variable_name(variable) == provider.property)
                }),
        );
    }
    remove_unused_members(provider, &body, &mut removed);
    remove_members(editor, source, removed)?;
    Ok(())
}

/// The cookie classes the listener creates.
fn struct_classes(ops: &[Op], classes: &mut Vec<&'static str>) {
    for op in ops {
        let entries = match op {
            Op::Code { .. } | Op::Return => continue,
            Op::If {
                then, otherwise, ..
            } => {
                struct_classes(then, classes);
                struct_classes(otherwise, classes);
                continue;
            }
            Op::Loop { body, .. } => {
                struct_classes(body, classes);
                continue;
            }
            Op::AddGroup(group) => {
                classes.push(COOKIE_GROUP);
                if group.cookie.is_none() {
                    classes.push(COOKIE_ENTRY_COLLECTION);
                }
                &group.entries
            }
            Op::AddEntries {
                fallback, entries, ..
            } => {
                if fallback.is_some() {
                    classes.extend([COOKIE_GROUP, COOKIE_ENTRY_COLLECTION]);
                }
                entries
            }
        };
        if !entries.is_empty() {
            classes.push(COOKIE_ENTRY);
        }
    }
}

/// Removes the decorated service from the constructor. Returns whether
/// nothing of the constructor is left.
fn rewrite_constructor(editor: &mut Editor, provider: &Provider, source: &str) -> Result<bool> {
    let constructor = &provider.constructor;
    let statements = super::arrays::method_statements(constructor).unwrap_or_default();
    let has_comments = constructor
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .skip_while(|token| token.kind().is_trivia())
        .any(|token| token.kind() == TK_BLOCK_COMMENT);
    if phpquery::parameters(constructor).count() == 1
        && statements.len() == usize::from(provider.assignment.is_some())
        && !has_comments
    {
        return Ok(true);
    }
    editor.remove_parameter(constructor, provider.parameter)?;
    if let Some(assignment) = &provider.assignment {
        let range = swlsp_rewrite::removal_range(source, assignment.range_trimmed_trivia())?;
        editor.replace_range(range, "")?;
    }
    remove_parameter_doc(editor, provider)?;
    Ok(false)
}

/// Removes the `@param` line of the decorated service.
fn remove_parameter_doc(editor: &mut Editor, provider: &Provider) -> Result<()> {
    let Some(parameter) = phpquery::parameters(&provider.constructor).nth(provider.parameter)
    else {
        return Ok(());
    };
    let name = phpquery::parameter_name(&parameter);
    let Some(doc) = leading_doc(&provider.constructor) else {
        return Ok(());
    };
    let mut start = 0;
    for line in doc.1.split_inclusive('\n') {
        if line.contains("@param")
            && contains_name(line, &name)
            && line.ends_with('\n')
            && start > 0
        {
            let from = u32::from(doc.0.start()) + start;
            editor.replace_range(range(from, from + line.len() as u32), "")?;
        }
        start += line.len() as u32;
    }
    Ok(())
}

fn range(start: u32, end: u32) -> TextRange {
    TextRange::new(TextSize::from(start), TextSize::from(end))
}

/// The docblock above a member.
fn leading_doc(member: &SyntaxNode) -> Option<(TextRange, String)> {
    member
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .take_while(|token| token.kind().is_trivia())
        .filter(|token| token.kind() == TK_BLOCK_COMMENT && token.text().starts_with("/**"))
        .last()
        .map(|token| (token.text_range(), token.text().to_owned()))
}

/// A member with its docblock.
fn owned_range(member: &SyntaxNode) -> TextRange {
    let own = member.range_trimmed_trivia();
    leading_doc(member).map_or(own, |(doc, _)| TextRange::new(doc.start(), own.end()))
}

/// Adds the private members that only the replaced code used.
fn remove_unused_members(provider: &Provider, body: &str, removed: &mut Vec<SyntaxNode>) {
    let Some(class_body) = phpquery::class_body(&provider.class) else {
        return;
    };
    let candidates: Vec<(SyntaxNode, String)> = class_body
        .children()
        .filter(|member| phpquery::declaration_visibility(member) == "private")
        .filter_map(|member| Some((member.clone(), member_name(&member)?)))
        .collect();
    loop {
        let mut changed = false;
        for (member, name) in &candidates {
            if removed.contains(member) {
                continue;
            }
            // Members nothing used before are not this fix's business.
            let was_used = std::iter::once(&provider.method)
                .chain(removed.iter())
                .any(|user| mentions_member(&compact(user), name));
            let is_used = mentions_member(body, name)
                || class_body
                    .children()
                    .filter(|other| {
                        other != member && *other != provider.method && !removed.contains(other)
                    })
                    .any(|other| mentions_member(&compact(&other), name));
            if was_used && !is_used {
                removed.push(member.clone());
                changed = true;
            }
        }
        if !changed {
            return;
        }
    }
}

fn member_name(member: &SyntaxNode) -> Option<String> {
    match member.kind() {
        PHP_METHOD_DECLARATION => Some(phpquery::method_name(member)),
        PHP_PROPERTY_DECLARATION => match phpquery::property_variables(member).as_slice() {
            [variable] => Some(phpquery::variable_name(variable)),
            _ => None,
        },
        PHP_CLASS_CONST_DECLARATION => match phpquery::constant_names(member).as_slice() {
            [name] => Some(compact(name)),
            _ => None,
        },
        _ => None,
    }
}

fn mentions_member(text: &str, name: &str) -> bool {
    ["->", "::", "::$"]
        .iter()
        .any(|access| contains_name(text, &format!("{access}{name}")))
}

/// Removes class members; neighbours go as one range. The members that remain
/// stay separated by a blank line when the removed ones had one.
fn remove_members(editor: &mut Editor, source: &str, members: Vec<SyntaxNode>) -> Result<()> {
    let mut ranges: Vec<TextRange> = members.iter().map(owned_range).collect();
    ranges.sort_by_key(|range| range.start());
    ranges.dedup();
    let is_blank = |gap: &str| gap.matches('\n').count() > 1;
    // Each with whether a blank line is between its members.
    let mut merged: Vec<(TextRange, bool)> = Vec::new();
    for range in ranges {
        if let Some((last, blank)) = merged.last_mut() {
            let gap = &source[usize::from(last.end())..usize::from(range.start())];
            if gap.trim().is_empty() {
                *last = TextRange::new(last.start(), range.end());
                *blank |= is_blank(gap);
                continue;
            }
        }
        merged.push((range, false));
    }
    for (range, blank) in merged {
        let before = source[..usize::from(range.start())].trim_end();
        let after = &source[usize::from(range.end())..];
        let next = after.trim_start();
        let gap = &after[..after.len() - next.len()];
        let above = is_blank(&source[before.len()..usize::from(range.start())]);
        let start = TextSize::from(before.len() as u32);
        if next.starts_with('}') {
            editor.replace_range(TextRange::new(start, range.end()), "")?;
        } else if !before.ends_with('{') && !above && gap.contains('\n') && (blank || is_blank(gap))
        {
            let indent = gap.rsplit('\n').next().unwrap_or("");
            let end = range.end() + TextSize::from(gap.len() as u32);
            editor.replace_range(TextRange::new(start, end), format!("\n\n{indent}"))?;
        } else {
            editor.replace_range(swlsp_rewrite::removal_range(source, range)?, "")?;
        }
    }
    Ok(())
}

struct Indent {
    member: String,
    unit: &'static str,
}

impl Indent {
    fn of(source: &str, member: &SyntaxNode) -> Self {
        let start = usize::from(member.range_trimmed_trivia().start());
        let line = source[..start].rsplit('\n').next().unwrap_or("");
        let member: String = line
            .chars()
            .take_while(|c| matches!(c, ' ' | '\t'))
            .collect();
        let unit = if member.contains('\t') { "\t" } else { "    " };
        Self { member, unit }
    }
}

/// Lines of the method body with their depth.
type Lines = Vec<(usize, String)>;

struct Writer<'e, 's> {
    editor: &'e mut Editor<'s>,
    event: String,
    group: String,
    entry: String,
    entries: String,
}

impl<'e, 's> Writer<'e, 's> {
    fn new(editor: &'e mut Editor<'s>, provider: &Provider) -> Self {
        // Kept code may already use one of the names.
        let kept = format!("{:?}", provider.ops);
        let free = |name: &str| {
            let mut candidate = name.to_owned();
            let mut number = 2;
            while contains_name(&kept, &format!("${candidate}")) {
                candidate = format!("{name}{number}");
                number += 1;
            }
            candidate
        };
        Self {
            event: free("event"),
            group: free("cookieGroup"),
            entry: free("cookieEntry"),
            entries: free("cookieEntries"),
            editor,
        }
    }

    fn ops(&mut self, ops: &[Op], depth: usize, lines: &mut Lines) -> Result<()> {
        let mut previous_code = true;
        for op in ops {
            let code = matches!(op, Op::Code { .. });
            // Comments stay attached to what they describe.
            let after_comment = lines
                .last()
                .is_some_and(|(_, line)| line.starts_with("//") || line.starts_with("/*"));
            let starts_block = lines.last().is_none_or(|(_, line)| line.ends_with('{'));
            if !starts_block && !after_comment && !(code && previous_code) {
                lines.push((depth, String::new()));
            }
            previous_code = code;
            self.op(op, depth, lines)?;
        }
        Ok(())
    }

    fn op(&mut self, op: &Op, depth: usize, lines: &mut Lines) -> Result<()> {
        let mut line = |text: String| lines.push((depth, text));
        match op {
            Op::Code { text, .. } => text.lines().for_each(|it| line(it.to_owned())),
            Op::Return => line("return;".to_owned()),
            Op::If {
                condition,
                then,
                otherwise,
            } => {
                line(format!("if ({condition}) {{"));
                self.ops(then, depth + 1, lines)?;
                if !otherwise.is_empty() {
                    lines.push((depth, "} else {".to_owned()));
                    self.ops(otherwise, depth + 1, lines)?;
                }
                lines.push((depth, "}".to_owned()));
            }
            Op::Loop { header, body } => {
                line(format!("{header} {{"));
                self.ops(body, depth + 1, lines)?;
                lines.push((depth, "}".to_owned()));
            }
            Op::AddGroup(group) if group.cookie.is_some() => {
                self.new_group(group, depth, lines)?;
                self.group_properties(group, depth, lines);
                lines.push((
                    depth,
                    format!(
                        "${}->cookieGroupCollection->add(${});",
                        self.event, self.group
                    ),
                ));
            }
            // Shopware merged a group into the one of that name, with the
            // properties of the last.
            Op::AddGroup(group) => {
                self.group_or_new(&group.name, group, true, &group.entries, depth, lines)?;
            }
            Op::AddEntries {
                name,
                fallback: Some(group),
                entries,
            } => self.group_or_new(name, group, false, entries, depth, lines)?,
            Op::AddEntries {
                name,
                fallback: None,
                entries,
            } => {
                line(format!(
                    "${} = ${}->cookieGroupCollection->get({name})?->getEntries();",
                    self.entries, self.event
                ));
                let target = format!("${}?->add", self.entries);
                self.add_entries(&target, entries, depth, lines)?;
            }
        }
        Ok(())
    }

    /// Adds `entries` to the group `name`, or to a new `group`. With
    /// `updates`, an existing group gets the properties of `group` too.
    fn group_or_new(
        &mut self,
        name: &str,
        group: &Group,
        updates: bool,
        entries: &[Entry],
        depth: usize,
        lines: &mut Lines,
    ) -> Result<()> {
        let collection = self.editor.class_reference(COOKIE_ENTRY_COLLECTION)?;
        let variable = self.group.clone();
        let groups = format!("${}->cookieGroupCollection", self.event);
        lines.push((depth, format!("${variable} = {groups}->get({name});")));
        lines.push((depth, format!("if (${variable} === null) {{")));
        self.new_group(group, depth + 1, lines)?;
        if !updates {
            self.group_properties(group, depth + 1, lines);
        }
        lines.push((
            depth + 1,
            format!("${variable}->setEntries(new {collection}());"),
        ));
        lines.push((depth + 1, format!("{groups}->add(${variable});")));
        lines.push((depth, "}".to_owned()));
        if updates {
            self.group_properties(group, depth, lines);
        }
        let target = format!("${variable}->getEntries()?->add");
        self.add_entries(&target, entries, depth, lines)
    }

    fn new_group(&mut self, group: &Group, depth: usize, lines: &mut Lines) -> Result<()> {
        let class = self.editor.class_reference(COOKIE_GROUP)?;
        let variable = &self.group;
        lines.push((depth, format!("${variable} = new {class}({});", group.name)));
        Ok(())
    }

    fn group_properties(&self, group: &Group, depth: usize, lines: &mut Lines) {
        let variable = &self.group;
        for (property, value) in [
            ("isRequired", &group.required),
            ("description", &group.description),
        ] {
            if let Some(value) = value {
                lines.push((depth, format!("${variable}->{property} = {value};")));
            }
        }
        if let Some(cookie) = &group.cookie {
            lines.push((depth, format!("${variable}->setCookie({cookie});")));
            for (property, value) in [("value", &group.value), ("expiration", &group.expiration)] {
                if let Some(value) = value {
                    lines.push((depth, format!("${variable}->{property} = {value};")));
                }
            }
        }
    }

    fn add_entries(
        &mut self,
        target: &str,
        entries: &[Entry],
        depth: usize,
        lines: &mut Lines,
    ) -> Result<()> {
        let class = self.editor.class_reference(COOKIE_ENTRY)?;
        let variable = &self.entry;
        for entry in entries {
            lines.push((depth, String::new()));
            lines.push((
                depth,
                format!("${variable} = new {class}({});", entry.cookie),
            ));
            for (property, value) in [
                ("name", &entry.name),
                ("description", &entry.description),
                ("value", &entry.value),
                ("expiration", &entry.expiration),
                ("hidden", &entry.hidden),
            ] {
                if let Some(value) = value {
                    lines.push((depth, format!("${variable}->{property} = {value};")));
                }
            }
            lines.push((depth, format!("{target}(${variable});")));
        }
        Ok(())
    }
}
