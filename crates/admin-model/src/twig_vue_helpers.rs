//! Pure Twig/Vue expression and member-merge helpers.

use crate::*;

/// The static `this.`-relative member path of a template expression.
pub fn vue_static_template_expression(expression: &str) -> Option<Vec<VueStaticExpressionSegment>> {
    let mut expression = expression.trim().to_owned();
    if let Some((left, right)) = split_vue_top_level_operator(&expression, "??")
        && unwrap_vue_expression_parentheses(&right) == "[]"
    {
        expression = left.to_string();
    }
    while expression.len() >= 2
        && expression.as_bytes()[0] == b'('
        && matching_slot_delimiter(&expression, 0, b'(', b')') == Some(expression.len() - 1)
    {
        expression = expression[1..expression.len() - 1].trim().to_owned();
    }
    if expression.is_empty() {
        return None;
    }
    if expression.starts_with("this.") {
        return vue_static_this_expression(&expression);
    }
    if !is_vue_identifier_start(expression.as_bytes()[0]) {
        return None;
    }
    vue_static_this_expression(&format!("this.{expression}"))
}

pub fn merge_twig_vue_members(
    base: &[TwigVueMember],
    overlay: &[TwigVueMember],
) -> Vec<TwigVueMember> {
    let mut result = base.to_vec();
    let mut positions: HashMap<String, usize> = HashMap::with_capacity(result.len());
    for (index, member) in result.iter().enumerate() {
        positions.insert(member.name.clone(), index);
    }
    for member in overlay {
        let mut member = member.clone();
        if let Some(&index) = positions.get(&member.name) {
            let existing = &result[index];
            if member.documentation.is_empty() {
                member.documentation = existing.documentation.clone();
            }
            if member.type_.is_empty() {
                member.type_ = existing.type_.clone();
            }
            if member.definition_path.is_empty() {
                member.definition_path = existing.definition_path.clone();
                member.definition_line = existing.definition_line;
            }
            if member.definition_range == AdminSourceRange::default() {
                member.definition_range = existing.definition_range.clone();
            }
            if member.nested_members.is_empty() && !member.nested_complete {
                member.nested_members = existing.nested_members.clone();
                member.nested_complete = existing.nested_complete;
            }
            result[index] = member;
            continue;
        }
        positions.insert(member.name.clone(), result.len());
        result.push(member);
    }
    result.sort_by(|left, right| left.name.cmp(&right.name));
    result
}

pub fn merge_known_twig_vue_members(
    base: &[TwigVueMember],
    overlay: &[TwigVueMember],
) -> Vec<TwigVueMember> {
    let known: HashSet<&str> = base.iter().map(|member| member.name.as_str()).collect();
    let filtered: Vec<TwigVueMember> = overlay
        .iter()
        .filter(|member| known.contains(member.name.as_str()))
        .cloned()
        .collect();
    merge_twig_vue_members(base, &filtered)
}
