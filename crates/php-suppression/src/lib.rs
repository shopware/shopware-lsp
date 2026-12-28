//! Parses source-level diagnostic suppression directives and matches them to
//! Shopware LSP's stable PHP diagnostic identifiers.

use std::collections::HashMap;

use swlsp_textutil::lowercase;

#[cfg(test)]
mod tests;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Directive {
    identifiers: Vec<String>,
    wildcard: bool,
}

/// An immutable, line-indexed collection of suppression directives. Sources
/// without supported markers yield an empty set.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Set {
    line_starts: Vec<usize>,
    lines: HashMap<usize, Vec<Directive>>,
}

const IGNORE_NEXT_LINE: &str = "@phpstan-ignore-next-line";
const IGNORE_LINE: &str = "@phpstan-ignore-line";
const IGNORE: &str = "@phpstan-ignore";

/// Recognizes PHPStan's ignore, ignore-line, and ignore-next-line forms, plus
/// JetBrains' noinspection form. Ordinary ignore/noinspection comments apply
/// to their inline statement or the next non-comment source line.
pub fn parse(source: &str) -> Set {
    if !contains_suppression_marker(source) {
        return Set::default();
    }
    let (text_lines, starts) = source_lines(source);
    let mut result = Set {
        line_starts: starts,
        lines: HashMap::new(),
    };
    let line_count = text_lines.len();
    for (line_index, line) in text_lines.iter().enumerate() {
        // Markers are found in the lowercased copy and the original line is
        // sliced at the same byte offsets; `slice_from`/`slice_to` move them
        // to a character boundary.
        let lower = lowercase(line);
        if let Some(marker) = lower.find(IGNORE_NEXT_LINE) {
            let directive =
                parse_directive(slice_from(line, marker + IGNORE_NEXT_LINE.len()), false);
            result.add_phpstan_target(&text_lines, line_index + 1, directive);
            continue;
        }
        if let Some(marker) = lower.find(IGNORE_LINE) {
            let directive = parse_directive(slice_from(line, marker + IGNORE_LINE.len()), false);
            result.add(line_index, directive, line_count);
            continue;
        }
        if let Some(marker) = lower.find(IGNORE) {
            let target = directive_target(&text_lines, line_index, marker);
            let directive = parse_directive(slice_from(line, marker + IGNORE.len()), false);
            if target > line_index {
                result.add_phpstan_target(&text_lines, target, directive);
            } else {
                result.add(target, directive, line_count);
            }
            continue;
        }
        if let Some((marker, length)) = no_inspection_marker(&lower) {
            let target = directive_target(&text_lines, line_index, marker);
            let directive = parse_directive(slice_from(line, marker + length), true);
            result.add(target, directive, line_count);
        }
    }
    if result.lines.is_empty() {
        return Set::default();
    }
    result
}

impl Set {
    fn add(&mut self, line: usize, value: Directive, line_count: usize) {
        if line >= line_count {
            return;
        }
        self.lines.entry(line).or_default().push(value);
    }

    fn add_phpstan_target(&mut self, lines: &[&str], target: usize, value: Directive) {
        let line_count = lines.len();
        if target >= line_count {
            return;
        }
        if let Some(declaration) = line_after_attributes(lines, target)
            && declaration != target
        {
            self.add(declaration, value.clone(), line_count);
        }
        self.add(target, value, line_count);
    }

    /// Reports whether no directive was recognized.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Reports whether a directive targeting the line containing the byte
    /// `offset` accepts the diagnostic `code`.
    pub fn suppresses(&self, offset: u32, code: &str) -> bool {
        let Some(&last_start) = self.line_starts.last() else {
            return false;
        };
        if self.lines.is_empty() || code.is_empty() {
            return false;
        }
        let position = (offset as usize).min(last_start);
        let line = self
            .line_starts
            .partition_point(|&start| start <= position)
            .saturating_sub(1);
        self.lines.get(&line).is_some_and(|directives| {
            directives.iter().any(|candidate| {
                candidate.wildcard
                    || candidate
                        .identifiers
                        .iter()
                        .any(|identifier| identifier_matches(identifier, code))
            })
        })
    }
}

fn source_lines(source: &str) -> (Vec<&str>, Vec<usize>) {
    let lines: Vec<&str> = source.split('\n').collect();
    let mut starts = Vec::with_capacity(lines.len());
    let mut position = 0;
    for line in &lines {
        starts.push(position);
        position += line.len() + 1;
    }
    (lines, starts)
}

fn directive_target(lines: &[&str], line_index: usize, marker: usize) -> usize {
    let line = lines[line_index];
    let prefix = slice_to(line, marker).trim();
    if !prefix.is_empty() && !comment_only_prefix(prefix) {
        return line_index;
    }
    let from_marker = slice_from(line, marker);
    if let Some(close) = from_marker.find("*/")
        && !from_marker[close + 2..].trim().is_empty()
    {
        return line_index;
    }
    next_code_line(lines, line_index)
}

fn comment_only_prefix(prefix: &str) -> bool {
    let prefix = prefix.trim();
    prefix.starts_with("//")
        || (prefix.starts_with('#') && !prefix.starts_with("#["))
        || prefix.starts_with("/*")
        || prefix.starts_with('*')
}

fn next_code_line(lines: &[&str], start: usize) -> usize {
    let mut in_block_comment = lines[start]
        .find("/*")
        .is_some_and(|open| !lines[start][open..].contains("*/"));
    for (index, line) in lines.iter().enumerate().skip(start + 1) {
        let mut line = line.trim();
        if in_block_comment {
            let Some(close) = line.find("*/") else {
                continue;
            };
            in_block_comment = false;
            line = line[close + 2..].trim();
            if line.is_empty() {
                continue;
            }
        }
        if line.is_empty()
            || line.starts_with("//")
            || (line.starts_with('#') && !line.starts_with("#["))
            || line.starts_with('*')
        {
            continue;
        }
        if let Some(body) = line.strip_prefix("/*") {
            if let Some(close) = body.find("*/") {
                if !body[close + 2..].trim().is_empty() {
                    return index;
                }
                continue;
            }
            in_block_comment = true;
            continue;
        }
        return index;
    }
    start + 1
}

/// When a standalone `@phpstan-ignore` targets a PHP 8 attribute (`#[...]`),
/// PHPStan reports declaration-level errors on the first attribute line
/// (`Node::getStartLine()`), whereas Shopware LSP anchors them on the
/// declaration header following the attributes. Returns that header line when
/// `start` begins an attribute list.
fn line_after_attributes(lines: &[&str], start: usize) -> Option<usize> {
    if !lines.get(start)?.trim_start().starts_with("#[") {
        return None;
    }
    let mut bracket_depth: usize = 0;
    let mut in_block_comment = false;
    let mut quote: Option<u8> = None;

    for (index, line) in lines.iter().enumerate().skip(start) {
        let bytes = line.as_bytes();
        let mut cursor = 0;
        while cursor < bytes.len() {
            if let Some(delim) = quote {
                if bytes[cursor] == b'\\' {
                    cursor = (cursor + 2).min(bytes.len());
                    continue;
                }
                if bytes[cursor] == delim {
                    quote = None;
                }
                cursor += 1;
                continue;
            }
            if in_block_comment {
                if starts_with_at(bytes, cursor, b"*/") {
                    in_block_comment = false;
                    cursor += 2;
                } else {
                    cursor += 1;
                }
                continue;
            }
            if bracket_depth == 0 {
                cursor = skip_ascii_whitespace(bytes, cursor);
                if cursor >= bytes.len()
                    || starts_with_at(bytes, cursor, b"//")
                    || (bytes[cursor] == b'#' && !starts_with_at(bytes, cursor, b"#["))
                {
                    break;
                }
                if starts_with_at(bytes, cursor, b"/*") {
                    in_block_comment = true;
                    cursor += 2;
                    continue;
                }
                if starts_with_at(bytes, cursor, b"#[") {
                    bracket_depth = 1;
                    cursor += 2;
                    continue;
                }
                return Some(index);
            }
            if starts_with_at(bytes, cursor, b"//") {
                break;
            }
            if starts_with_at(bytes, cursor, b"/*") {
                in_block_comment = true;
                cursor += 2;
                continue;
            }
            match bytes[cursor] {
                b'\'' | b'"' => quote = Some(bytes[cursor]),
                b'[' => bracket_depth += 1,
                b']' => bracket_depth -= 1,
                b'#' if !starts_with_at(bytes, cursor, b"#[") => break,
                _ => {}
            }
            cursor += 1;
        }
    }
    None
}

fn starts_with_at(bytes: &[u8], offset: usize, prefix: &[u8]) -> bool {
    bytes
        .get(offset..offset + prefix.len())
        .is_some_and(|slice| slice == prefix)
}

fn skip_ascii_whitespace(bytes: &[u8], mut offset: usize) -> usize {
    while offset < bytes.len() && bytes[offset].is_ascii_whitespace() {
        offset += 1;
    }
    offset
}

fn no_inspection_marker(lower: &str) -> Option<(usize, usize)> {
    if let Some(marker) = lower.find("@noinspection") {
        return Some((marker, "@noinspection".len()));
    }
    lower
        .find("noinspection")
        .map(|marker| (marker, "noinspection".len()))
}

fn parse_directive(source: &str, inspection: bool) -> Directive {
    let source = source.trim();
    if source.is_empty()
        || source.starts_with("*/")
        || source.starts_with("//")
        || source.starts_with('(')
        || source.starts_with('-')
    {
        return Directive {
            identifiers: Vec::new(),
            wildcard: true,
        };
    }
    let source = match source.find('(') {
        Some(reason) => &source[..reason],
        None => source,
    };
    let mut identifiers = Vec::new();
    for field in source
        .split(|character: char| character.is_whitespace() || character == ',')
        .filter(|field| !field.is_empty())
    {
        let field = field.trim_matches(['*', '/', ';', ':', '[', ']', '{', '}']);
        if field.is_empty() {
            continue;
        }
        if !inspection && !field.contains('.') && field != "*" {
            break;
        }
        identifiers.push(lowercase(field));
    }
    let wildcard = identifiers.is_empty();
    Directive {
        identifiers,
        wildcard,
    }
}

fn identifier_matches(identifier: &str, code: &str) -> bool {
    let identifier = lowercase(identifier.trim());
    let identifier = identifier.as_str();
    let code = lowercase(code.trim());
    if identifier == "*" || identifier == "all" || identifier == code {
        return true;
    }
    match code.as_str() {
        "php.unusedimport" => {
            identifier == "phpunusedaliasinspection" || identifier == "phpunusedimportinspection"
        }
        "php.returntype" => {
            identifier.starts_with("return.")
                || identifier == "cast.string"
                || identifier == "vartag.type"
                || identifier == "phpreturndoctypemismatchinspection"
                || identifier == "phpinconsistentreturnpointsinspection"
        }
        "php.arguments" => {
            identifier.starts_with("argument.")
                || identifier.starts_with("arguments.")
                || identifier == "phpparamsinspection"
                || identifier == "phpmethodparameterscountmismatchinspection"
        }
        "php.deprecated" => {
            identifier.contains("deprecated") || identifier == "phpdeprecationinspection"
        }
        "php.undefined" | "php.undefinedvariable" => {
            identifier.contains("notfound")
                || identifier.contains("undefined")
                || identifier.starts_with("phpundefined")
        }
        "php.override" => identifier.contains("override"),
        "php.inheritance" => {
            identifier.contains("inheritance")
                || identifier.contains("extends")
                || identifier.contains("implements")
        }
        "php.abstract" => identifier.contains("abstract"),
        "php.matchmissing" => {
            identifier == "match.unhandled" || identifier == "phpunhandledmatchconditioninspection"
        }
        "php.matchimpossible" => {
            identifier == "match.alwaysfalse"
                || identifier == "phpmatchconditionnevermatchesinspection"
        }
        "php.visibility" => {
            identifier.contains("visibility")
                || identifier.contains("access")
                || identifier == "phpaccessmodifiersinspection"
        }
        "php.parse" => identifier.contains("syntax") || identifier.contains("parse"),
        "php.version" => {
            identifier.contains("languagelevel")
                || identifier.contains("phpversion")
                || identifier == "version"
        }
        code => shopware_identifier_matches(identifier, code),
    }
}

/// Maps `shopwarelabs/phpstan-shopware` rule identifiers to Shopware LSP's
/// corresponding diagnostic codes. Both arguments are already lowercased.
fn shopware_identifier_matches(identifier: &str, code: &str) -> bool {
    match code {
        "shopware.php.decorator.concrete_extension" => {
            identifier == "shopware.class.extends.abstract"
        }
        "shopware.php.context.default" => {
            identifier == "shopware.disallow.default.context.creation"
        }
        "shopware.php.function.disallowed" => identifier == "shopware.disallowfunctions",
        "shopware.php.session.function" => identifier == "shopware.disallowsessionfunctions",
        "shopware.php.glob_brace" => identifier == "shopware.forbidglobbrace",
        "shopware.php.internal.class_extension" => identifier == "shopware.internalclassextends",
        "shopware.php.internal.function_call" => identifier == "shopware.internalfunctioncall",
        "shopware.php.internal.method_call" => identifier == "shopware.internalmethodcall",
        "shopware.criteria.id-filter" => identifier == "shopware.dal.filterbyid",
        "shopware.php.session.payment_handler" => {
            identifier == "shopware.sessionusageinpaymenthandler"
        }
        "shopware.php.session.store_api" => identifier == "shopware.sessionusageinstoreapi",
        "shopware.php.session.constructor" => identifier == "shopware.sessionusageinconstructor",
        "shopware.php.user.store_token" => identifier == "shopware.nouserentitygetstoretoken",
        "shopware.php.scheduled_task.interval" => identifier == "shopware.scheduledtasklowinterval",
        "shopware.php.foreign_key_checks.disabled" => identifier == "shopware.foreign.key.checks",
        "shopware.php.repository.in_loop" => identifier == "shopware.noentityrepositoryinloop",
        "shopware.php.superglobal" => identifier == "shopware.nosuperglobals",
        "shopware.php.filesystem.local_write" => identifier == "shopware.forbidlocaldiskwrite",
        "shopware.php.listener.route_condition" => {
            identifier == "shopware.bestpractise.preferrouteeventlistener"
        }
        "shopware.dal.entity_property.missing" => {
            identifier == "shopware.bestpractise.dal.propertymissing"
        }
        "shopware.dal.entity_property.readonly" => {
            identifier == "shopware.bestpractise.dal.propertyreadonly"
        }
        "shopware.dal.entity_property.private" => {
            identifier == "shopware.bestpractise.dal.propertyprivate"
        }
        "shopware.dal.entity_property.getter_missing" => {
            identifier == "shopware.bestpractise.dal.nogetter"
        }
        "shopware.dal.entity_property.setter_missing" => {
            identifier == "shopware.bestpractise.dal.nosetter"
        }
        "shopware.php.system_config.sales_channel" => {
            identifier == "shopware.forwardsaleschannelcontext"
        }
        "shopware.php.crypto.predictable_salt" => identifier == "shopware.forbidpredictablesalt",
        "shopware.php.crypto.weak_key" => identifier == "shopware.forbidweakcryptokey",
        "shopware.php.cookie.insecure" => identifier == "shopware.forbidinsecurecookie",
        "shopware.php.cookie.symfony_insecure" => {
            identifier == "shopware.forbidinsecuresymfonycookie"
        }
        "shopware.php.tls.verification_disabled" => {
            identifier == "shopware.forbiddisabledsslverification"
        }
        "shopware.php.response.empty" => identifier == "shopware.noemptyresponse",
        "shopware.migration.announced.internal" => matches!(
            identifier,
            "shopware.futureincompatibility.methodbecomesinternal"
                | "shopware.futureincompatibility.classbecomesinternal"
                | "shopware.futureincompatibility.extendsclassbecominginternal"
        ),
        "shopware.migration.announced.final" => {
            identifier == "shopware.futureincompatibility.extendsclassbecomingfinal"
        }
        "shopware.migration.announced.abstract" => matches!(
            identifier,
            "shopware.method.becomes.abstract"
                | "shopware.futureincompatibility.missingbecomesabstractmethodimplementation"
        ),
        "shopware.migration.announced.visibility" => matches!(
            identifier,
            "shopware.futureincompatibility.methodvisibilitychange"
                | "shopware.futureincompatibility.propertyvisibilitychange"
        ),
        "shopware.migration.announced.parameter.removed" => {
            identifier == "shopware.futureincompatibility.parameterremoval"
        }
        "shopware.migration.announced.parameter.renamed" => {
            identifier == "shopware.futureincompatibility.parameternamechange"
        }
        "shopware.migration.announced.parameter.required" => {
            identifier == "shopware.futureincompatibility.newrequiredparameter"
        }
        "shopware.migration.announced.parameter.type" => matches!(
            identifier,
            "shopware.futureincompatibility.newparametertype"
                | "shopware.futureincompatibility.parametertypenarrowing"
        ),
        "shopware.migration.announced.property.readonly" => {
            identifier == "shopware.futureincompatibility.propertybecomesreadonly"
        }
        "shopware.migration.announced.property.type" => {
            identifier == "shopware.futureincompatibility.propertytypenarrowing"
        }
        "shopware.migration.announced.property.redeclared" => {
            identifier == "shopware.futureincompatibility.propertyredeclaration"
        }
        "shopware.migration.declaration.parameter.add" => {
            identifier == "shopware.futureincompatibility.missingnewoptionalparameterinoverride"
        }
        "shopware.migration.declaration.type" => matches!(
            identifier,
            "shopware.futureincompatibility.parametertypewideninginoverride"
                | "shopware.futureincompatibility.returntypenarrowinginoverride"
        ),
        "shopware.migration.arguments.add_default" => {
            identifier == "shopware.futureincompatibility.parameterdefaultvaluechange"
        }
        "shopware.migration.api.class.rename" => {
            identifier == "shopware.futureincompatibility.classmoved"
        }
        _ => false,
    }
}

/// Cheap prefilter: whether `source` contains a marker candidate. Both
/// markers are ASCII without Unicode case-fold equivalents of equal byte
/// length, so an ASCII case-insensitive window comparison finds every
/// case-insensitive occurrence.
fn contains_suppression_marker(source: &str) -> bool {
    let bytes = source.as_bytes();
    bytes.iter().enumerate().any(|(index, &byte)| {
        let marker: &[u8] = match byte {
            b'@' => IGNORE.as_bytes(),
            b'n' | b'N' => b"noinspection",
            _ => return false,
        };
        bytes.len() - index >= marker.len()
            && bytes[index..index + marker.len()].eq_ignore_ascii_case(marker)
    })
}

/// `&line[start..]`, clamped to the line and moved forward to a character
/// boundary.
fn slice_from(line: &str, start: usize) -> &str {
    let mut start = start.min(line.len());
    while !line.is_char_boundary(start) {
        start += 1;
    }
    &line[start..]
}

/// `&line[..end]`, clamped to the line and moved back to a character
/// boundary.
fn slice_to(line: &str, end: usize) -> &str {
    let mut end = end.min(line.len());
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    &line[..end]
}
