//! The options a bundle declares in its configuration tree.
//!
//! The tree is built by one fluent chain per section. Each call moves a
//! cursor: `arrayNode('cache')` enters a node, `end()` leaves it. Replaying
//! a chain gives the path of every option in it, and the calls made on the
//! node describe it. Sections built by another method are followed through
//! `append($this->section())` or through the parameter that receives the root
//! node.

use std::collections::{HashMap, HashSet};

use swlsp_parser_php::query as php;
use swlsp_parser_php::syntax::{
    PHP_ARROW_FUNCTION, PHP_ASSIGNMENT_EXPRESSION, PHP_CLOSURE, PHP_FOREACH_STATEMENT,
    PHP_MEMBER_CALL, PHP_OBJECT_CREATION, PHP_PARENTHESIZED, PHP_STRING, PHP_VARIABLE,
};
use swlsp_php::NameResolver;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt, TextRange};
use swlsp_textutil::lowercase;

use crate::expression::{Expressions, static_text};
use crate::option::{ANY_KEY, ConfigOption, Deprecation, NodeKind, OptionDefault};

/// How many variables, parameters and sections are followed for one option.
const MAX_DEPTH: usize = 8;
const DEFAULT_MESSAGE: &str = "The child node \"%node%\" at path \"%path%\" is deprecated.";

#[derive(Clone, Debug, PartialEq, Eq)]
enum Frame {
    /// A node, `None` when its name is not a literal.
    Node(Option<Name>),
    /// What `children()`, `validate()` and `beforeNormalization()` return:
    /// `end()` goes back to the node.
    Builder,
}

/// The key of a node and where it is written.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Name {
    key: String,
    range: TextRange,
}

type Cursor = Vec<Frame>;

/// Every option below the roots of `class`, sorted by path.
pub(crate) fn options(class: &SyntaxNode, resolver: &NameResolver) -> Vec<ConfigOption> {
    let mut tree = Tree {
        expressions: Expressions::new(class, resolver),
        sections: HashMap::new(),
        parameters: HashMap::new(),
        own_calls: own_calls(class),
        singulars: Vec::new(),
        open: Vec::new(),
        extra_keys: Vec::new(),
        methods: php::methods(class)
            .iter()
            .map(|method| lowercase(&php::method_name(method)))
            .collect(),
        options: HashMap::new(),
    };
    for call in php::calls(class, &[]) {
        // A chain is replayed once, from its outermost call.
        if call.kind() == PHP_MEMBER_CALL && !is_receiver(&call) {
            tree.replay(&call);
        }
    }
    // Which methods build sections is known only now.
    for call in php::calls(class, &[]) {
        tree.find_hidden_options(&call);
    }
    for path in tree.open {
        if let Some(option) = tree.options.get_mut(&path) {
            option.open = true;
        }
    }
    for (path, keys) in tree.extra_keys {
        if let Some(option) = tree.options.get_mut(&path) {
            option.extra_keys.extend(keys);
        }
    }
    for (path, singular) in tree.singulars {
        if let Some(option) = tree.options.get_mut(&path) {
            option.singular = singular;
        }
    }
    let mut result: Vec<ConfigOption> = tree.options.into_values().collect();
    result.sort_by(|left, right| left.path.cmp(&right.path));
    fill_replacements(&mut result);
    result
}

/// Whether `call` is made on `$this`.
fn is_own_call(call: &SyntaxNode) -> bool {
    call.kind() == PHP_MEMBER_CALL
        && php::call_receiver(call).is_some_and(|receiver| {
            receiver.kind() == PHP_VARIABLE && php::variable_name(&receiver) == "this"
        })
}

fn is_closure(function: &SyntaxNode) -> bool {
    matches!(function.kind(), PHP_CLOSURE | PHP_ARROW_FUNCTION)
}

/// Whether `call` is what another call of the same chain is made on.
fn is_receiver(call: &SyntaxNode) -> bool {
    call.parent().is_some_and(|parent| {
        parent.kind() == PHP_MEMBER_CALL && php::call_receiver(&parent).as_ref() == Some(call)
    })
}

struct Tree<'a> {
    expressions: Expressions<'a>,
    /// Where the section a method builds is appended, by method name.
    sections: HashMap<String, Vec<Cursor>>,
    /// Where the callers pass a parameter from, by method name and position.
    parameters: HashMap<(String, usize), Vec<Cursor>>,
    /// The `$this->method()` calls, by lowercase method name.
    own_calls: HashMap<String, Vec<SyntaxNode>>,
    /// The singular names given to options.
    singulars: Vec<(Vec<String>, String)>,
    /// The options that may have more below them than was found.
    open: Vec<Vec<String>>,
    /// Keys accepted below options that are no options themselves.
    extra_keys: Vec<(Vec<String>, Vec<String>)>,
    /// The lowercase names of the methods of the class.
    methods: HashSet<String>,
    options: HashMap<Vec<String>, ConfigOption>,
}

impl Tree<'_> {
    fn replay(&mut self, chain: &SyntaxNode) {
        let Some((base, calls)) = split_chain(chain) else {
            return;
        };
        let mut cursors = self.base_cursors(&base, 0);
        for (index, call) in calls.iter().enumerate() {
            if cursors.is_empty() {
                return;
            }
            let method = method_name(call);
            for cursor in &cursors {
                self.describe(cursor, &method, call);
                if method == "beforenormalization" {
                    self.normalized(cursor, &calls[index + 1..]);
                }
            }
            cursors.retain_mut(|cursor| advance(cursor, &method, call));
            for cursor in &cursors {
                self.declare(cursor, &method, call);
            }
        }
    }

    /// Records the node that `call` just entered.
    fn declare(&mut self, cursor: &Cursor, method: &str, call: &SyntaxNode) {
        let Some(kind) = node_kind(method, call) else {
            return;
        };
        let Some((path, range)) = path(cursor) else {
            // The name is computed.
            self.open_at(&cursor[..cursor.len() - 1]);
            return;
        };
        // `arrayNode('adapters', 'adapter')` since Symfony 7.4.
        if kind == NodeKind::Array
            && method == "arraynode"
            && let Some(singular) = text_argument(call, 1)
        {
            self.singulars.push((path.clone(), singular));
        }
        self.option(path, kind, range);
    }

    fn option(&mut self, path: Vec<String>, kind: NodeKind, range: TextRange) -> &mut ConfigOption {
        self.options
            .entry(path)
            .or_insert_with_key(|path| ConfigOption {
                path: path.clone(),
                kind,
                range,
                ..ConfigOption::default()
            })
    }

    /// Notes that the node at `cursor`, or the one it is in, may have more
    /// options than the ones that are found.
    fn open_at(&mut self, cursor: &[Frame]) {
        let end = cursor
            .iter()
            .rposition(|frame| matches!(frame, Frame::Node(_)));
        if let Some((path, _)) = end.and_then(|end| path(&cursor[..=end])) {
            self.open.push(path);
        }
    }

    /// Finds nodes that code outside of this class may add options to.
    fn find_hidden_options(&mut self, call: &SyntaxNode) {
        let method = lowercase(&php::call_method_name(call));
        let own = is_own_call(call) && self.methods.contains(&method);
        // Older bundles look for the methods of `TreeBuilder` like this.
        let checks = php::call_name(call).trim_start_matches('\\') == "method_exists";
        if own || checks {
            return;
        }
        if call.kind() == PHP_MEMBER_CALL && method == "append" {
            let known = php::argument_expression(call, 0).is_some_and(|section| {
                is_own_call(&section) && self.sections.contains_key(&method_name(&section))
            });
            if !known && let Some(receiver) = php::call_receiver(call) {
                for cursor in self.cursors(&receiver, 0) {
                    self.open_at(&cursor);
                }
            }
            return;
        }
        for argument in php::arguments(call).filter_map(|argument| argument.children().last()) {
            if matches!(argument.kind(), PHP_VARIABLE | PHP_MEMBER_CALL) {
                for cursor in self.cursors(&argument, 0) {
                    self.open_at(&cursor);
                }
            }
        }
    }

    /// Reads which keys the calls after `beforeNormalization()` handle.
    fn normalized(&mut self, cursor: &Cursor, calls: &[SyntaxNode]) {
        let Some((path, _)) = path(cursor) else {
            return;
        };
        let mut keys = Vec::new();
        for call in calls {
            match method_name(call).as_str() {
                "end" => break,
                // The value is no map.
                "ifstring" | "ifnull" | "casttoarray" => return,
                _ => {}
            }
            // Loops and array functions can accept any key.
            let computed = !php::nodes(call, &[PHP_FOREACH_STATEMENT]).is_empty()
                || php::arguments(call)
                    .flat_map(|argument| php::calls(&argument, &[]))
                    .any(|call| {
                        let name = php::call_name(&call);
                        let name = name.trim_start_matches('\\');
                        name.starts_with("array_")
                            && !matches!(name, "array_key_exists" | "array_is_list")
                    });
            if computed {
                self.open.push(path);
                return;
            }
            for argument in php::arguments(call) {
                keys.extend(
                    php::nodes(&argument, &[PHP_STRING])
                        .iter()
                        .filter_map(static_text),
                );
            }
        }
        self.extra_keys.push((path, keys));
    }

    /// Applies a call that describes the node at `cursor`.
    fn describe(&mut self, cursor: &Cursor, method: &str, call: &SyntaxNode) {
        if !matches!(cursor.last(), Some(Frame::Node(_))) {
            return;
        }
        let argument = |index| php::argument_expression(call, index);
        // The default of the option `enabled` that the call adds.
        let mut toggle: Option<Option<&str>> = None;
        let update: Box<dyn FnOnce(&mut ConfigOption)> = match method {
            "info" => {
                let Some(info) = text_argument(call, 0) else {
                    return;
                };
                Box::new(|option| option.info = info)
            }
            "isrequired" => Box::new(|option| option.required = true),
            "defaulttrue" => default(OptionDefault::Yaml("true".to_owned())),
            "defaultfalse" => default(OptionDefault::Yaml("false".to_owned())),
            "defaultnull" => default(OptionDefault::Yaml("null".to_owned())),
            "defaultvalue" => {
                match argument(0).and_then(|value| self.expressions.default(&value)) {
                    Some(value) => default(value),
                    None => return,
                }
            }
            "values" | "enumfqcn" | "enumclass" => {
                let Some(argument) = argument(0) else { return };
                let values = self.expressions.values(&argument);
                Box::new(|option| option.values = values)
            }
            "setdeprecated" => {
                let Some(deprecation) = deprecation(call) else {
                    return;
                };
                Box::new(|option| option.deprecation = Some(deprecation))
            }
            "canbeenabled" => {
                toggle = Some(Some("false"));
                Box::new(|_| {})
            }
            "canbedisabled" => {
                toggle = Some(Some("true"));
                Box::new(|_| {})
            }
            "fixxmlconfig" => {
                let (Some(singular), Some((mut path, _))) = (text_argument(call, 0), path(cursor))
                else {
                    return;
                };
                path.push(text_argument(call, 1).unwrap_or_else(|| format!("{singular}s")));
                self.singulars.push((path, singular));
                return;
            }
            "ignoreextrakeys" => Box::new(|option| option.open = true),
            // The entries of a list name themselves with this key.
            "useattributeaskey" => {
                if let (Some(key), Some((mut path, _))) = (text_argument(call, 0), path(cursor)) {
                    path.push(ANY_KEY.to_owned());
                    self.extra_keys.push((path, vec![key]));
                }
                return;
            }
            // `->{$enableIfStandalone(...)}()` picks one of the two.
            "" => {
                toggle = Some(None);
                Box::new(|_| {})
            }
            _ => return,
        };
        let Some((mut path, range)) = path(cursor) else {
            return;
        };
        let option = self.option(path.clone(), NodeKind::Array, range);
        update(option);
        if let Some(deprecation) = &mut option.deprecation {
            deprecation.fill_placeholders(&path);
        }
        if let Some(enabled) = toggle
            && option.kind == NodeKind::Array
        {
            let info = text_argument(call, 0);
            path.push("enabled".to_owned());
            let option = self.option(path, NodeKind::Boolean, range);
            option.default = enabled.map(|value| OptionDefault::Yaml(value.to_owned()));
            option.info = info.unwrap_or_default();
        }
    }

    /// Where `expression` stands in the tree; several places when a section
    /// is used more than once.
    fn cursors(&mut self, expression: &SyntaxNode, depth: usize) -> Vec<Cursor> {
        if depth > MAX_DEPTH {
            return Vec::new();
        }
        let Some((base, calls)) = split_chain(expression) else {
            return Vec::new();
        };
        let mut result = self.base_cursors(&base, depth);
        for call in &calls {
            let method = method_name(call);
            result.retain_mut(|cursor| advance(cursor, &method, call));
        }
        result
    }

    fn base_cursors(&mut self, base: &SyntaxNode, depth: usize) -> Vec<Cursor> {
        match base.kind() {
            PHP_VARIABLE => self.variable_cursors(base, depth),
            PHP_OBJECT_CREATION => self.section_cursors(base, depth),
            _ => Vec::new(),
        }
    }

    /// The value last assigned to a variable, or the arguments of the calls
    /// when it is a parameter.
    fn variable_cursors(&mut self, variable: &SyntaxNode, depth: usize) -> Vec<Cursor> {
        let name = php::variable_name(variable);
        if name == "this" {
            return Vec::new();
        }
        let Some(function) = php::function_like_at(variable) else {
            return Vec::new();
        };
        self.named_cursors(&name, variable, &function, depth)
    }

    /// What the variable `name` of `function` holds before `before`.
    fn named_cursors(
        &mut self,
        name: &str,
        before: &SyntaxNode,
        function: &SyntaxNode,
        depth: usize,
    ) -> Vec<Cursor> {
        let value = php::nodes(function, &[PHP_ASSIGNMENT_EXPRESSION])
            .into_iter()
            .rfind(|assignment| {
                assignment.text_range().end() <= before.text_range().start()
                    && php::function_like_at(assignment).as_ref() == Some(function)
                    && assignment.children().next().is_some_and(|target| {
                        target.kind() == PHP_VARIABLE && php::variable_name(&target) == name
                    })
            })
            .and_then(|assignment| php::assignment_value(&assignment));
        if let Some(value) = value {
            return self.cursors(&value, depth + 1);
        }
        let position = php::parameters(function)
            .position(|parameter| php::parameter_name(&parameter).strip_prefix('$') == Some(name));
        if is_closure(function) {
            // A parameter can be anything, the others come from outside.
            let outside = function
                .parent()
                .filter(|_| position.is_none())
                .and_then(|parent| php::function_like_at(&parent));
            return outside.map_or_else(Vec::new, |outside| {
                self.named_cursors(name, function, &outside, depth + 1)
            });
        }
        let Some(position) = position else {
            return Vec::new();
        };
        let key = (lowercase(&php::method_name(function)), position);
        if let Some(known) = self.parameters.get(&key) {
            return known.clone();
        }
        let arguments: Vec<SyntaxNode> = self
            .calls_of(&key.0)
            .iter()
            .filter_map(|call| php::argument_expression(call, position))
            .collect();
        let result: Vec<Cursor> = arguments
            .iter()
            .flat_map(|argument| self.cursors(argument, depth + 1))
            .collect();
        self.parameters.insert(key, result.clone());
        result
    }

    /// What `new TreeBuilder('name')` builds: the root of the bundle, or a
    /// section below the places it is appended to. `new NodeBuilder()` and
    /// `new ArrayNodeDefinition('name')` build sections too.
    fn section_cursors(&mut self, creation: &SyntaxNode, depth: usize) -> Vec<Cursor> {
        let builder = php::object_class_name(creation);
        let node = if builder.ends_with("NodeBuilder") {
            Some(Frame::Builder)
        } else if builder.ends_with("TreeBuilder") || builder.ends_with("NodeDefinition") {
            literal_name(creation).map(|name| Frame::Node(Some(name)))
        } else {
            return Vec::new();
        };
        let Some(function) =
            php::function_like_at(creation).filter(|function| !is_closure(function))
        else {
            return Vec::new();
        };
        let method = lowercase(&php::method_name(&function));
        if method == "getconfigtreebuilder" {
            // Without a name, the legacy `root('name')` follows.
            return vec![node.into_iter().collect()];
        }
        let Some(node) = node else {
            return Vec::new();
        };
        if !self.sections.contains_key(&method) {
            let parents: Vec<SyntaxNode> = self
                .calls_of(&method)
                .iter()
                .filter_map(appended_to)
                .collect();
            let cursors = parents
                .iter()
                .flat_map(|parent| self.cursors(parent, depth + 1))
                .collect();
            self.sections.insert(method.clone(), cursors);
        }
        self.sections[&method]
            .iter()
            .map(|parent| parent.iter().cloned().chain([node.clone()]).collect())
            .collect()
    }

    fn calls_of(&self, method: &str) -> &[SyntaxNode] {
        self.own_calls.get(method).map_or(&[], Vec::as_slice)
    }
}

fn default(value: OptionDefault) -> Box<dyn FnOnce(&mut ConfigOption)> {
    Box::new(|option| option.default = Some(value))
}

/// The expression a chain starts with, and its calls in the order they run.
fn split_chain(expression: &SyntaxNode) -> Option<(SyntaxNode, Vec<SyntaxNode>)> {
    let mut calls = Vec::new();
    let mut base = expression.clone();
    loop {
        base = match base.kind() {
            PHP_PARENTHESIZED => base.children().next()?,
            PHP_MEMBER_CALL => {
                let receiver = php::call_receiver(&base)?;
                calls.push(base);
                receiver
            }
            _ => break,
        };
    }
    calls.reverse();
    Some((base, calls))
}

/// The lowercase name of the called method, empty when it is computed.
fn method_name(call: &SyntaxNode) -> String {
    let name = lowercase(&php::call_method_name(call));
    if name.contains(['$', '(']) {
        return String::new();
    }
    name
}

/// Moves `cursor` as the call does, `false` when it leaves the known tree.
fn advance(cursor: &mut Cursor, method: &str, call: &SyntaxNode) -> bool {
    match method {
        "children" | "validate" | "beforenormalization" => cursor.push(Frame::Builder),
        "end" => return cursor.pop().is_some() && !cursor.is_empty(),
        "getrootnode" | "getnode" => {}
        // The builder of older Symfony versions has no name of its own.
        "root" if cursor.is_empty() => cursor.push(Frame::Node(literal_name(call))),
        "root" => {}
        "find" => return false,
        // `->{$kind}('name')`
        "" if matches!(cursor.last(), Some(Frame::Builder)) => {
            cursor.push(Frame::Node(literal_name(call)));
        }
        _ if method.ends_with("prototype") => {
            cursor.push(Frame::Node(Some(Name {
                key: ANY_KEY.to_owned(),
                // An entry is described by the map or list it belongs to.
                range: path(cursor).map_or_else(|| call.range_trimmed_trivia(), |(_, range)| range),
            })));
        }
        _ if method.ends_with("node") => cursor.push(Frame::Node(literal_name(call))),
        _ => {}
    }
    true
}

/// The kind of the node a call enters.
fn node_kind(method: &str, call: &SyntaxNode) -> Option<NodeKind> {
    if method.is_empty() {
        return Some(NodeKind::Variable);
    }
    if matches!(method, "getrootnode" | "root") {
        return Some(NodeKind::Array);
    }
    if method == "prototype" {
        let kind = text_argument(call, 0)?;
        return Some(NodeKind::from_name(&kind));
    }
    method
        .strip_suffix("prototype")
        .or_else(|| method.strip_suffix("node"))
        .filter(|kind| !matches!(*kind, "" | "get"))
        .map(NodeKind::from_name)
}

/// The keys of the node at `cursor` and where it is declared, `None` when a
/// key is not known.
fn path(cursor: &[Frame]) -> Option<(Vec<String>, TextRange)> {
    let Some(Frame::Node(Some(last))) = cursor.last() else {
        return None;
    };
    let keys = cursor
        .iter()
        .filter_map(|frame| match frame {
            Frame::Node(name) => Some(name.as_ref().map(|name| name.key.clone())),
            Frame::Builder => None,
        })
        .collect::<Option<_>>()?;
    Some((keys, last.range))
}

fn text_argument(call: &SyntaxNode, index: usize) -> Option<String> {
    php::argument_expression(call, index).and_then(|value| static_text(&value))
}

fn literal_name(call: &SyntaxNode) -> Option<Name> {
    let argument = php::argument_expression(call, 0)?;
    let key = static_text(&argument).filter(|name| !name.is_empty())?;
    Some(Name {
        key,
        range: php::string_content_range(&argument),
    })
}

/// What the section built by the call `section` is appended to.
fn appended_to(section: &SyntaxNode) -> Option<SyntaxNode> {
    let append = section.parent().and_then(|parent| php::call_at(&parent))?;
    let appended = php::argument_expression(&append, 0)?;
    (php::call_method_name(&append).eq_ignore_ascii_case("append")
        && appended.text_range() == section.text_range())
    .then(|| php::call_receiver(&append))
    .flatten()
}

fn own_calls(class: &SyntaxNode) -> HashMap<String, Vec<SyntaxNode>> {
    let mut result: HashMap<String, Vec<SyntaxNode>> = HashMap::new();
    for call in php::calls(class, &[]) {
        if is_own_call(&call) {
            result.entry(method_name(&call)).or_default().push(call);
        }
    }
    result
}

fn deprecation(call: &SyntaxNode) -> Option<Deprecation> {
    let argument = |index| php::argument_expression(call, index).map(|value| static_text(&value));
    let (package, version, message) = match (argument(0), argument(1), argument(2)) {
        // Before Symfony 5.1 the message was the only argument.
        (Some(message), None, None) => (String::new(), String::new(), message?),
        (package, version, message) => (
            package.flatten().unwrap_or_default(),
            version.flatten().unwrap_or_default(),
            message.unwrap_or_else(|| Some(DEFAULT_MESSAGE.to_owned()))?,
        ),
    };
    Some(Deprecation {
        package,
        version,
        replacement: advised_option(&message),
        message,
    })
}

/// The option `message` says to use.
fn advised_option(message: &str) -> Option<String> {
    // `use the "x" option`, but not `use per-metric "x"`: that is another one.
    let advice = message
        .get(message.to_ascii_lowercase().rfind("use ")? + 4..)?
        .trim_start_matches("the ");
    let quote = advice
        .chars()
        .next()
        .filter(|quote| matches!(quote, '"' | '`' | '\''))?;
    advice[1..]
        .split(quote)
        .next()
        .filter(|name| !name.is_empty() && !name.contains(['.', '%', ' ']))
        .map(str::to_owned)
}

/// Keeps only the replacements that stand beside the deprecated option with
/// the same type.
fn fill_replacements(options: &mut [ConfigOption]) {
    let kinds: HashMap<Vec<String>, NodeKind> = options
        .iter()
        .map(|option| (option.path.clone(), option.kind.clone()))
        .collect();
    for option in options {
        let (Some(deprecation), Some((own, parent))) =
            (&mut option.deprecation, option.path.split_last())
        else {
            continue;
        };
        let kind = &option.kind;
        deprecation.replacement = deprecation.replacement.take().filter(|name| {
            let sibling: Vec<String> = parent.iter().chain([name]).cloned().collect();
            name != own && kinds.get(&sibling) == Some(kind)
        });
    }
}
