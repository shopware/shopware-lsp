//! SCSS variables as fields of a theme's `theme.json`.
//!
//! Shopware's `ThemeCompiler` writes each field as `$key: value;` in front of
//! all styles, those of Bootstrap included. So a field gives its variable the
//! same value everywhere, and only a value that stands on its own fits.

use serde_json::Value;
use swlsp_language::LanguageId;
use swlsp_lsp::{BoxError, Context, DocumentResolver, TextDocument};
use swlsp_parser_scss::query;
use swlsp_parser_scss::syntax::{
    SCSS_DECLARATION, SCSS_FUNCTION_CALL, TK_COLON, TK_IDENTIFIER, TK_LINE_BREAK, TK_LINE_COMMENT,
    TK_NUMBER, TK_OPEN_PAREN,
};
use swlsp_rewrite::{DocumentPlan, Edit};
use swlsp_style::StyleArea;
use swlsp_syntax::{SyntaxElement, SyntaxNode, SyntaxToken};
use swlsp_theme::NewThemeField;
use swlsp_uriutil::{file_uri, filepath};

use crate::imports::theme_file;

/// The `theme.json` that configures the styles of `document`, when it is a
/// stylesheet of a theme.
pub(crate) fn theme_of(document: &TextDocument) -> Option<String> {
    let path = filepath::clean(&swlsp_uriutil::path(&document.uri).ok()?);
    (document.language == Some(LanguageId::Scss)
        && StyleArea::of(&path) != Some(StyleArea::Administration))
    .then(|| theme_file(&path))?
}

/// The change of the `theme.json` at `path` that adds `field`, `None` when it
/// does not exist or can't take the field.
pub(crate) fn field_plan(
    ctx: &Context,
    documents: &dyn DocumentResolver,
    path: &str,
    field: &NewThemeField,
) -> Result<Option<DocumentPlan>, BoxError> {
    // Unsaved changes of an open file count.
    let Ok(snapshot) = documents.resolve_document(ctx, &file_uri(path)) else {
        ctx.check()?;
        return Ok(None);
    };
    let document = &snapshot.document;
    Ok(
        swlsp_theme::add_theme_field(document.source(), field).map(|(range, text)| {
            DocumentPlan::new(
                document.uri.clone(),
                snapshot.version,
                document.source_arc().clone(),
                vec![Edit::new(range, text)],
            )
            .with_line_index(document.line_index_arc().clone())
        }),
    )
}

/// The field for a variable nothing defines: its type follows from its name
/// or the property that uses it, and its value is left to the developer.
/// Shopware compiles an empty value to `null`, which Sass leaves out.
pub(crate) fn empty_field(name: &str, usage: &SyntaxNode) -> NewThemeField {
    let property = usage
        .ancestors()
        .find(|node| node.kind() == SCSS_DECLARATION)
        .and_then(|declaration| {
            declaration
                .children_with_tokens()
                .filter_map(SyntaxElement::into_token)
                .find(|token| token.kind() == TK_IDENTIFIER)
        })
        .map(|token| token.text().to_lowercase())
        .unwrap_or_default();
    let name_in_lower_case = name.to_lowercase();
    let kind = if name_in_lower_case.contains("color")
        || property.ends_with("color")
        || matches!(property.as_str(), "fill" | "stroke")
    {
        "color"
    } else if is_font_family(&name_in_lower_case) || property == "font-family" {
        "fontFamily"
    } else {
        "text"
    };
    NewThemeField {
        key: name.to_owned(),
        kind: kind.to_owned(),
        value: "".into(),
    }
}

/// The type and value of a field that stands for the value of `declaration`
/// (`$name: value !default;`).
///
/// `None` when the value can't stand in front of all styles or means
/// something else there: one that reads another variable or calls a function
/// of the project, a map, or a boolean, which Shopware writes as a number.
pub(crate) fn field_value(declaration: &SyntaxNode, name: &str) -> Option<(String, Value)> {
    let tokens: Vec<SyntaxToken> = declaration
        .descendants_with_tokens()
        .filter_map(SyntaxElement::into_token)
        .skip_while(|token| token.kind() != TK_COLON)
        .skip(1)
        // `!default` and `!global`, or the end of the declaration.
        .take_while(|token| !matches!(token.text(), "!" | ";"))
        .collect();
    let text: String = tokens.iter().map(SyntaxToken::text).collect();
    let text = text.trim();
    let unusable = tokens.iter().any(|token| {
        // Comments, and a map or list in parentheses of its own.
        matches!(token.kind(), TK_LINE_COMMENT)
            || token.text().starts_with("/*")
            || token.kind() == TK_LINE_BREAK
            || (token.kind() == TK_OPEN_PAREN
                && !token
                    .parent()
                    .and_then(|list| list.parent())
                    .is_some_and(|call| call.kind() == SCSS_FUNCTION_CALL))
    });
    if text.is_empty()
        || unusable
        || text.contains(['$', '{', '\n'])
        || matches!(text, "true" | "false" | "null")
    {
        return None;
    }
    let calls = query::nodes(declaration, &[SCSS_FUNCTION_CALL]);
    if !calls.iter().all(|call| {
        query::function_name(call)
            .is_some_and(|name| CSS_FUNCTIONS.contains(&name.to_lowercase().as_str()))
    }) {
        return None;
    }
    if is_color(text) {
        return Some(("color".to_owned(), text.into()));
    }
    if let Ok(number) = text.parse::<i64>()
        && number.to_string() == text
    {
        return Some(("number".to_owned(), number.into()));
    }
    let single = tokens
        .iter()
        .filter(|token| !token.kind().is_trivia())
        .count()
        == 1;
    let kind = if text
        .rsplit(',')
        .next()
        .is_some_and(|last| GENERIC_FONTS.contains(&last.trim()))
        || (is_font_family(&name.to_lowercase())
            && !tokens.iter().any(|token| token.kind() == TK_NUMBER)
            && !(single && text == "inherit"))
    {
        "fontFamily"
    } else {
        "text"
    };
    Some((kind.to_owned(), text.into()))
}

fn is_font_family(name: &str) -> bool {
    name.contains("font") && name.contains("family")
}

/// Whether Shopware's `SCSSValidator` takes `text` for a color. It replaces
/// any other value of a `color` field with a transparent one.
fn is_color(text: &str) -> bool {
    if let Some(hex) = text.strip_prefix('#') {
        return matches!(hex.len(), 3 | 4 | 6 | 8)
            && hex.chars().all(|digit| digit.is_ascii_hexdigit());
    }
    if NAMED_COLORS.split_whitespace().any(|name| name == text) {
        return true;
    }
    let Some((function, arguments)) = text.strip_suffix(')').and_then(|text| text.split_once('('))
    else {
        return false;
    };
    let arguments: Vec<&str> = arguments.split(',').map(str::trim).collect();
    let whole = |text: &str, max: u16| {
        !text.is_empty()
            && text.bytes().all(|byte| byte.is_ascii_digit())
            && text.parse::<u16>().is_ok_and(|number| number <= max)
    };
    let percent = |text: &str| text.strip_suffix('%').is_some_and(|text| whole(text, 100));
    let alpha = |text: &str| {
        percent(text)
            || matches!(text, "0" | "1")
            || text
                .strip_prefix("0.")
                .or_else(|| text.strip_prefix('.'))
                .is_some_and(|digits| {
                    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
                })
    };
    let channels = match (function, arguments.as_slice()) {
        ("rgb" | "hsl", channels @ [_, _, _]) => channels,
        ("rgba" | "hsla", [channels @ .., last]) if channels.len() == 3 && alpha(last) => channels,
        _ => return false,
    };
    if function.starts_with("rgb") {
        channels.iter().all(|channel| whole(channel, 255))
    } else {
        whole(channels[0], 360) && channels[1..].iter().all(|channel| percent(channel))
    }
}

/// The functions of CSS a value can call. One of the project is not defined
/// yet where the fields are written.
const CSS_FUNCTIONS: [&str; 24] = [
    "blur",
    "calc",
    "clamp",
    "cubic-bezier",
    "drop-shadow",
    "hsl",
    "hsla",
    "linear-gradient",
    "max",
    "min",
    "minmax",
    "radial-gradient",
    "repeat",
    "rgb",
    "rgba",
    "rotate",
    "scale",
    "steps",
    "translate",
    "translatex",
    "translatey",
    "url",
    "var",
    "env",
];

const GENERIC_FONTS: [&str; 6] = [
    "sans-serif",
    "serif",
    "monospace",
    "cursive",
    "fantasy",
    "system-ui",
];

const NAMED_COLORS: &str = "aliceblue antiquewhite aqua aquamarine azure beige bisque black \
    blanchedalmond blue blueviolet brown burlywood cadetblue chartreuse chocolate coral \
    cornflowerblue cornsilk crimson cyan darkblue darkcyan darkgoldenrod darkgray darkgreen \
    darkgrey darkkhaki darkmagenta darkolivegreen darkorange darkorchid darkred darksalmon \
    darkseagreen darkslateblue darkslategray darkslategrey darkturquoise darkviolet deeppink \
    deepskyblue dimgray dimgrey dodgerblue firebrick floralwhite forestgreen fuchsia gainsboro \
    ghostwhite gold goldenrod gray green greenyellow grey honeydew hotpink indianred indigo ivory \
    khaki lavender lavenderblush lawngreen lemonchiffon lightblue lightcoral lightcyan \
    lightgoldenrodyellow lightgray lightgreen lightgrey lightpink lightsalmon lightseagreen \
    lightskyblue lightslategray lightslategrey lightsteelblue lightyellow lime limegreen linen \
    magenta maroon mediumaquamarine mediumblue mediumorchid mediumpurple mediumseagreen \
    mediumslateblue mediumspringgreen mediumturquoise mediumvioletred midnightblue mintcream \
    mistyrose moccasin navajowhite navy oldlace olive olivedrab orange orangered orchid \
    palegoldenrod palegreen paleturquoise palevioletred papayawhip peachpuff peru pink plum \
    powderblue purple rebeccapurple red rosybrown royalblue saddlebrown salmon sandybrown \
    seagreen seashell sienna silver skyblue slateblue slategray slategrey snow springgreen \
    steelblue tan teal thistle tomato turquoise violet wheat white whitesmoke yellow yellowgreen";
