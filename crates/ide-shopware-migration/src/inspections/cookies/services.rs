//! Turning the decorator's service definition into an event listener, in
//! XML, YAML and PHP service files.

use swlsp_lsp::{BoxError, TextDocument};
use swlsp_parser_php::query as phpquery;
use swlsp_parser_php::syntax::{PHP_ARGUMENT_LIST, PHP_ARRAY, PHP_ARRAY_ITEM, PHP_MEMBER_CALL};
use swlsp_parser_xml::query as xmlquery;
use swlsp_parser_xml::syntax::{XML_ELEMENT, XML_EMPTY_ELEMENT_TAG};
use swlsp_parser_yaml::query as yamlquery;
use swlsp_rewrite::{Builder, Edit, removal_range};
use swlsp_symfony::{Service, php_service_argument_references, service_configuration_in_document};
use swlsp_syntax::{Kind, SyntaxNode, SyntaxNodeExt, TextRange, TextSize};

use crate::diagnostics::is_cookie_decorator;

const LISTENER_TAG: &str = "kernel.event_listener";
/// The options that only make sense next to `decorates`.
const XML_ATTRIBUTES: [&str; 4] = [
    "decorates",
    "decoration-priority",
    "decoration-inner-name",
    "decoration-on-invalid",
];
const YAML_KEYS: [&str; 3] = [
    "decoration_priority",
    "decoration_inner_name",
    "decoration_on_invalid",
];

fn unsupported(message: &str) -> BoxError {
    message.to_owned().into()
}

/// The edits that register `class_name` as a listener wherever `document`
/// registers it as a decorator. `parameter` is the constructor position of
/// the decorated service.
pub(super) fn rewrite_services(
    path: &str,
    document: &TextDocument,
    class_name: &str,
    parameter: usize,
) -> Result<Vec<Edit>, BoxError> {
    let configuration =
        service_configuration_in_document(path, document.tree(), document.line_index());
    let root = document
        .root()
        .ok_or_else(|| unsupported("the service file has no syntax tree"))?;
    let source = document.source();
    let mut builder = Builder::new(source);
    let mut found = false;
    for service in configuration
        .services
        .iter()
        .filter(|service| is_cookie_decorator(service, class_name))
    {
        found = true;
        if !service.parent.is_empty() {
            return Err(unsupported("the service definition has a parent"));
        }
        if path.ends_with(".xml") {
            rewrite_xml(&mut builder, source, &root, service, parameter)?;
        } else if path.ends_with(".php") {
            rewrite_php(&mut builder, path, document, &root, service, parameter)?;
        } else {
            rewrite_yaml(&mut builder, source, &root, service, parameter)?;
        }
    }
    if !found {
        return Err(unsupported(
            "the service file no longer registers the cookie provider",
        ));
    }
    let edits = builder.finish()?;
    if path.ends_with(".php") {
        return Ok(swlsp_php_imports::remove_orphaned_imports(source, edits)?);
    }
    Ok(edits)
}

/// The argument at `index` was the decorated service. An autowired service
/// need not name it.
fn check_argument(
    found: Option<usize>,
    parameter: usize,
    service: &Service,
) -> Result<(), BoxError> {
    match found {
        Some(index) if index == parameter => Ok(()),
        None if service.autowire => Ok(()),
        _ => Err(unsupported(
            "the decorated service is not the expected constructor argument",
        )),
    }
}

fn is_inner(reference: &str, service: &Service, custom: &str) -> bool {
    let reference = reference.trim_start_matches('@');
    reference == ".inner"
        || reference == format!("{}.inner", service.id)
        || (!custom.is_empty() && reference == custom)
}

/// Removes the item at `index` of a comma-separated list, with its line when
/// it has one of its own.
fn remove_item(
    builder: &mut Builder,
    source: &str,
    items: &[SyntaxNode],
    index: usize,
) -> Result<(), BoxError> {
    let own = items[index].range_trimmed_trivia();
    let after = &source[usize::from(own.end())..];
    let gap = after.len() - after.trim_start().len();
    let range = if after[gap..].starts_with(',') {
        let mut end = usize::from(own.end()) + gap + 1;
        // On one line the space behind the comma goes too.
        let spaces = source[end..].len() - source[end..].trim_start_matches(' ').len();
        if !source[end + spaces..].starts_with(['\r', '\n']) {
            end += spaces;
        }
        TextRange::new(own.start(), TextSize::from(end as u32))
    } else if index > 0 {
        TextRange::new(items[index - 1].range_trimmed_trivia().end(), own.end())
    } else {
        own
    };
    let line = source[..usize::from(range.start())]
        .rsplit('\n')
        .next()
        .unwrap_or("");
    let ends_line = source[usize::from(range.end())..].starts_with(['\r', '\n']);
    let range = if line.trim().is_empty() && ends_line {
        removal_range(source, range)?
    } else {
        range
    };
    builder.replace_range(range, "")?;
    Ok(())
}

// ---------------------------------------------------------------------------
// XML

fn rewrite_xml(
    builder: &mut Builder,
    source: &str,
    root: &SyntaxNode,
    service: &Service,
    parameter: usize,
) -> Result<(), BoxError> {
    let element = xmlquery::elements(root, &["service"])
        .into_iter()
        .find(|element| element.range_trimmed_trivia() == service.range)
        .ok_or_else(|| unsupported("the service definition changed"))?;
    let custom = xmlquery::attribute_values(&element)
        .get("decoration-inner-name")
        .cloned()
        .unwrap_or_default();
    for name in XML_ATTRIBUTES {
        if let Some(attribute) = xmlquery::attribute(&element, name) {
            // With the space, or the line break and indentation, before it.
            let end = attribute.range_trimmed_trivia().end();
            let start = source[..usize::from(attribute.range_trimmed_trivia().start())]
                .trim_end()
                .len();
            builder.replace_range(TextRange::new(TextSize::from(start as u32), end), "")?;
        }
    }
    let arguments = xmlquery::child_elements(&element, &["argument"]);
    let value = |argument: &SyntaxNode, name: &str| {
        xmlquery::attribute_values(argument)
            .get(name)
            .cloned()
            .unwrap_or_default()
    };
    let inner = arguments.iter().position(|argument| {
        value(argument, "type") == "service" && is_inner(&value(argument, "id"), service, &custom)
    });
    if let Some(index) = inner {
        let is_named = |argument: &SyntaxNode| value(argument, "key").starts_with('$');
        let is_numbered = |argument: &SyntaxNode| {
            !value(argument, "index").is_empty()
                || (!value(argument, "key").is_empty() && !is_named(argument))
        };
        if arguments.iter().any(is_numbered) {
            return Err(unsupported("the service definition numbers its arguments"));
        }
        if !is_named(&arguments[index]) {
            check_argument(Some(index), parameter, service)?;
        }
        // The listener tag takes the line of an only argument.
        if arguments.len() == 1 {
            builder.replace_range(
                arguments[index].range_trimmed_trivia(),
                format!("<tag name=\"{LISTENER_TAG}\"/>"),
            )?;
            return Ok(());
        }
        builder.replace_range(
            removal_range(source, arguments[index].range_trimmed_trivia())?,
            "",
        )?;
    } else {
        check_argument(None, parameter, service)?;
    }
    add_xml_tag(builder, source, &element)
}

fn add_xml_tag(builder: &mut Builder, source: &str, element: &SyntaxNode) -> Result<(), BoxError> {
    let tag = format!("<tag name=\"{LISTENER_TAG}\"/>");
    let own = element.range_trimmed_trivia();
    let indent = line_indent(source, own.start());
    let unit = if indent.contains('\t') { "\t" } else { "    " };
    if element
        .children()
        .any(|child| child.kind() == XML_EMPTY_ELEMENT_TAG)
    {
        let text = &source[usize::from(own.start())..usize::from(own.end())];
        let open = text
            .strip_suffix("/>")
            .ok_or_else(|| unsupported("the service definition is incomplete"))?;
        let start = usize::from(own.start()) + open.trim_end().len();
        builder.replace_range(
            TextRange::new(TextSize::from(start as u32), own.end()),
            format!(">\n{indent}{unit}{tag}\n{indent}</service>"),
        )?;
        return Ok(());
    }
    let children: Vec<SyntaxNode> = element
        .descendants()
        .filter(|node| {
            node.kind() == XML_ELEMENT && xmlquery::parent_element(node).as_ref() == Some(element)
        })
        .collect();
    let last = children
        .last()
        .ok_or_else(|| unsupported("the service definition has no content"))?
        .range_trimmed_trivia();
    let child_indent = line_indent(source, last.start());
    builder.insert(last.end().into(), format!("\n{child_indent}{tag}"))?;
    Ok(())
}

fn line_indent(source: &str, offset: TextSize) -> String {
    source[..usize::from(offset)]
        .rsplit('\n')
        .next()
        .unwrap_or("")
        .chars()
        .take_while(|c| matches!(c, ' ' | '\t'))
        .collect()
}

// ---------------------------------------------------------------------------
// PHP

fn enclosing(root: &SyntaxNode, range: TextRange, kinds: &[Kind]) -> Option<SyntaxNode> {
    root.covering_element(range)
        .ancestors()
        .find(|node| kinds.contains(&node.kind()))
}

fn rewrite_php(
    builder: &mut Builder,
    path: &str,
    document: &TextDocument,
    root: &SyntaxNode,
    service: &Service,
    parameter: usize,
) -> Result<(), BoxError> {
    let source = document.source();
    // `->decorate(...)` becomes `->tag(...)` in place.
    let decorate = root
        .descendants()
        .filter(|node| node.kind() == PHP_MEMBER_CALL)
        .filter(|call| phpquery::call_method_name(call) == "decorate")
        .find(|call| {
            phpquery::direct_child(call, PHP_ARGUMENT_LIST).is_some_and(|arguments| {
                arguments
                    .text_range()
                    .contains_range(service.decorates_range)
            })
        })
        .ok_or_else(|| unsupported("the service file configures the decorator in an array"))?;
    let custom = phpquery::argument_expression(&decorate, 1)
        .map(|name| phpquery::string_value(&name))
        .unwrap_or_default();
    let arguments = phpquery::direct_child(&decorate, PHP_ARGUMENT_LIST)
        .ok_or_else(|| unsupported("the decorate() call is incomplete"))?;
    let end = arguments.range_trimmed_trivia().end();
    let name_end = source[..usize::from(arguments.range_trimmed_trivia().start())]
        .trim_end()
        .len();
    let start = name_end - "decorate".len();
    if !source[start..name_end].eq_ignore_ascii_case("decorate") {
        return Err(unsupported("the decorate() call changed"));
    }
    builder.replace_range(
        TextRange::new(TextSize::from(start as u32), end),
        format!("tag('{LISTENER_TAG}')"),
    )?;

    let references = php_service_argument_references(path, root, document.line_index());
    let inner = references.iter().find(|reference| {
        reference.owner_service_id == service.id
            && reference.method_name.is_empty()
            && is_inner(&reference.service_id, service, &custom)
    });
    let Some(inner) = inner else {
        return check_argument(None, parameter, service);
    };
    let item = enclosing(root, inner.range, &[PHP_ARRAY_ITEM]).filter(|item| {
        !decorate.text_range().contains_range(item.text_range()) || {
            // Inside this definition's `args()` before `decorate()`.
            item.text_range().start() > decorate.text_range().start()
        }
    });
    let Some(item) = item else {
        return remove_php_arg_call(builder, source, root, inner.range);
    };
    let array = item
        .parent()
        .filter(|parent| parent.kind() == PHP_ARRAY)
        .ok_or_else(|| unsupported("the constructor arguments changed"))?;
    let items = phpquery::array_items(&array);
    let index = items
        .iter()
        .position(|other| *other == item)
        .ok_or_else(|| unsupported("the constructor arguments changed"))?;
    match phpquery::array_item_key(&item) {
        None => check_argument(Some(index), parameter, service)?,
        Some(key) if phpquery::string_value(&key).starts_with('$') => {}
        Some(_) => return Err(unsupported("the service definition numbers its arguments")),
    }
    let args = array
        .ancestors()
        .find(|node| node.kind() == PHP_MEMBER_CALL)
        .filter(|call| phpquery::call_method_name(call) == "args");
    if let (1, Some(args)) = (items.len(), args) {
        return remove_php_call(builder, source, &args);
    }
    remove_item(builder, source, &items, index)
}

/// Removes `->arg('$inner', service('.inner'))`.
fn remove_php_arg_call(
    builder: &mut Builder,
    source: &str,
    root: &SyntaxNode,
    reference: TextRange,
) -> Result<(), BoxError> {
    let call = root
        .covering_element(reference)
        .ancestors()
        .filter(|node| node.kind() == PHP_MEMBER_CALL)
        .find(|call| phpquery::call_method_name(call) == "arg")
        .filter(|call| {
            phpquery::string_argument(call, 0)
                .is_some_and(|name| phpquery::string_value(&name).starts_with('$'))
        })
        .ok_or_else(|| unsupported("the service definition numbers its arguments"))?;
    remove_php_call(builder, source, &call)
}

/// Removes the last call of a fluent chain, `->name(...)`.
fn remove_php_call(builder: &mut Builder, source: &str, call: &SyntaxNode) -> Result<(), BoxError> {
    let receiver = phpquery::call_receiver(call)
        .ok_or_else(|| unsupported("the service definition is not a call chain"))?;
    let start = receiver.range_trimmed_trivia().end();
    let end = call.range_trimmed_trivia().end();
    if source[usize::from(start)..usize::from(end)].contains("//") {
        return Err(unsupported("the service definition contains comments"));
    }
    builder.replace_range(TextRange::new(start, end), "")?;
    Ok(())
}

// ---------------------------------------------------------------------------
// YAML

fn rewrite_yaml(
    builder: &mut Builder,
    source: &str,
    root: &SyntaxNode,
    service: &Service,
    parameter: usize,
) -> Result<(), BoxError> {
    let decorates = yamlquery::ancestor_pair(&enclosing_node(root, service.decorates_range))
        .ok_or_else(|| unsupported("the service definition changed"))?;
    let config = decorates
        .parent()
        .filter(yamlquery::is_mapping)
        .ok_or_else(|| unsupported("the service definition changed"))?;
    if source[usize::from(config.range_trimmed_trivia().start())..].starts_with('{') {
        return Err(unsupported("the service definition is written on one line"));
    }
    let custom = yamlquery::property(&config, "decoration_inner_name")
        .map(|name| yamlquery::scalar_value(&name))
        .unwrap_or_default();
    for key in YAML_KEYS {
        if let Some(pair) = yamlquery::property_pair(&config, key) {
            builder.replace_range(own_lines(source, content_range(&pair)), "")?;
        }
    }
    if yamlquery::property(&config, "tags").is_some() {
        add_yaml_tag(builder, source, &config)?;
        builder.replace_range(own_lines(source, content_range(&decorates)), "")?;
    } else {
        builder.replace_range(
            content_range(&decorates),
            format!("tags: ['{LISTENER_TAG}']"),
        )?;
    }

    let Some(arguments) = yamlquery::property_pair(&config, "arguments") else {
        return check_argument(None, parameter, service);
    };
    let value = yamlquery::pair_value(&arguments)
        .ok_or_else(|| unsupported("the service has no arguments"))?;
    let is_inner_value = |value: Option<SyntaxNode>| {
        value.is_some_and(|value| {
            let text = yamlquery::scalar_value(&value);
            text.starts_with('@') && is_inner(&text, service, &custom)
        })
    };
    let (items, index) = if yamlquery::is_mapping(&value) {
        let pairs: Vec<SyntaxNode> = yamlquery::pairs(&value).collect();
        let Some(index) = pairs
            .iter()
            .position(|pair| is_inner_value(yamlquery::pair_value(pair)))
        else {
            return check_argument(None, parameter, service);
        };
        let named = yamlquery::pair_key(&pairs[index])
            .is_some_and(|key| yamlquery::scalar_value(&key).starts_with('$'));
        if !named {
            return Err(unsupported("the service definition numbers its arguments"));
        }
        (pairs, index)
    } else {
        let items: Vec<SyntaxNode> = yamlquery::items(&value).collect();
        let index = items
            .iter()
            .position(|item| is_inner_value(yamlquery::item_value(item)));
        check_argument(index, parameter, service)?;
        let Some(index) = index else {
            return Ok(());
        };
        (items, index)
    };
    if items.len() == 1 {
        builder.replace_range(own_lines(source, content_range(&arguments)), "")?;
        return Ok(());
    }
    let start = usize::from(content_range(&value).start());
    if source[start..].starts_with(['[', '{']) {
        return remove_item(builder, source, &items, index);
    }
    builder.replace_range(own_lines(source, content_range(&items[index])), "")?;
    Ok(())
}

fn enclosing_node(root: &SyntaxNode, range: TextRange) -> SyntaxNode {
    match root.covering_element(range) {
        swlsp_syntax::SyntaxElement::Node(node) => node,
        swlsp_syntax::SyntaxElement::Token(token) => token.parent().unwrap_or_else(|| root.clone()),
    }
}

/// The lines of `range`, which starts one. Blank lines below stay, as they
/// may separate two services.
fn own_lines(source: &str, range: TextRange) -> TextRange {
    let (start, end) = (usize::from(range.start()), usize::from(range.end()));
    let start = source[..start].rfind('\n').map_or(0, |at| at + 1);
    let end = source[end..]
        .find('\n')
        .map_or(source.len(), |at| end + at + 1);
    TextRange::new(TextSize::from(start as u32), TextSize::from(end as u32))
}

/// The range of `node` without surrounding whitespace, line breaks and
/// comments.
fn content_range(node: &SyntaxNode) -> TextRange {
    let mut tokens = node
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia() && !token.text().trim().is_empty());
    let Some(first) = tokens.next() else {
        return node.text_range();
    };
    let last = tokens.last().unwrap_or_else(|| first.clone());
    TextRange::new(first.text_range().start(), last.text_range().end())
}

fn add_yaml_tag(builder: &mut Builder, source: &str, config: &SyntaxNode) -> Result<(), BoxError> {
    let tags = yamlquery::property(config, "tags")
        .filter(yamlquery::is_sequence)
        .ok_or_else(|| unsupported("the tags of the service are not a list"))?;
    let items: Vec<SyntaxNode> = yamlquery::items(&tags).collect();
    let last = items
        .last()
        .map(content_range)
        .ok_or_else(|| unsupported("the tags of the service are empty"))?;
    let text = if source[usize::from(content_range(&tags).start())..].starts_with('[') {
        format!(", '{LISTENER_TAG}'")
    } else {
        format!("\n{}- '{LISTENER_TAG}'", line_indent(source, last.start()))
    };
    builder.insert(last.end().into(), text)?;
    Ok(())
}
