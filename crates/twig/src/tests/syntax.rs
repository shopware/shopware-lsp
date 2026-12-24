use swlsp_indexer::ParsedFile;
use swlsp_parser_twig::query as twigquery;
use swlsp_parser_twig::syntax::TWIG_LITERAL_STRING;
use swlsp_syntax::{SyntaxNode, SyntaxNodeExt};

use crate::*;

fn caret(source: &str) -> (String, u32) {
    let offset = source.find("<caret>").expect("caret");
    (source.replacen("<caret>", "", 1), offset as u32)
}

fn root_of(path: &str, source: &str) -> SyntaxNode {
    ParsedFile::new(path, source.as_bytes().to_vec())
        .syntax_tree()
        .expect("tree")
        .root()
}

#[test]
fn macros_in_document_collect_signature_and_ranges() {
    let source = "{## Renders a form input. ##}
{% macro input(
    ## HTML field name.
    name,
    ## Initial field value.
    value = '',
    required = false,
) %}
<input name=\"{{ name }}\" value=\"{{ value }}\">
{% endmacro %}
";
    let path = "/project/templates/macros/forms.html.twig";
    let macros = macros_in_document(path, &root_of(path, source));
    assert_eq!(macros.len(), 1);
    let definition = &macros[0];
    assert_eq!(definition.name, "input");
    assert_eq!(
        definition.signature(),
        "input(name, value = '', required = false)"
    );
    assert_eq!(definition.documentation, "Renders a form input.");
    assert_eq!(definition.templates, ["macros/forms.html.twig"]);
    assert_eq!(&source[definition.name_range], "input");
    let names: Vec<&str> = definition
        .parameters
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(names, ["name", "value", "required"]);
    assert_eq!(definition.parameters[0].documentation, "HTML field name.");
    assert_eq!(
        definition.parameters[1].documentation,
        "Initial field value."
    );
    assert_eq!(definition.parameters[2].documentation, "");
}

#[test]
fn macro_references_resolve_namespace_direct_alias_and_self() {
    let source = "{% import 'macros/forms.html.twig' as forms %}
{% from 'macros/forms.html.twig' import input as field %}
{% import _self as local %}
{{ forms.input('name') }}
{{ field('name') }}
{{ local.helper() }}
{% macro helper() %}{% endmacro %}
";
    let path = "/project/templates/page.html.twig";
    let root = root_of(path, source);
    let references = macro_references_in_document(path, &root);
    let input: Vec<_> = references
        .iter()
        .filter(|r| r.name == "input" && r.role == MacroReferenceRole::Usage)
        .collect();
    let helper: Vec<_> = references.iter().filter(|r| r.name == "helper").collect();
    assert_eq!(input.len(), 3);
    for reference in input {
        assert_eq!(reference.templates, ["macros/forms.html.twig"]);
    }
    assert_eq!(helper.len(), 2);
    assert_eq!(helper[0].role, MacroReferenceRole::Declaration);
    assert_eq!(helper[1].role, MacroReferenceRole::Usage);
    assert_eq!(helper[1].templates, ["page.html.twig"]);

    let offset = source.find("forms.input").unwrap() + "forms.".len();
    let node = root.node_at((offset as u32).into()).unwrap();
    let context = macro_completion_at(path, &root, &node).expect("context");
    assert_eq!(context.templates, ["macros/forms.html.twig"]);
}

#[test]
fn macro_completion_at_incomplete_namespace_accessor() {
    let source = "{% import 'macros/forms.html.twig' as forms %}\n{{ forms. }}\n";
    let path = "/project/templates/page.html.twig";
    let root = root_of(path, source);
    let offset = source.rfind("forms.").unwrap() + "forms.".len();
    let node = root.node_at((offset as u32).into()).unwrap();
    let context = macro_completion_at(path, &root, &node).expect("context");
    assert_eq!(context.templates, ["macros/forms.html.twig"]);
}

#[test]
fn twig_test_expressions() {
    let source =
        "{{ first is positive }} {{ second is not positive(1) }} {{ third is same as(3) }}";
    let expressions = test_expressions(&swlsp_parser_twig::parse(source).root());
    let names: Vec<&str> = expressions.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["positive", "positive", "same as"]);
    for expression in &expressions {
        assert_eq!(expression.name, &source[expression.range]);
    }
}

#[test]
fn twig_test_completion_at() {
    for (with_caret, prefix, found) in [
        ("{% if value is <caret> %}", "", true),
        ("{% if value is not <caret> %}", "", true),
        ("{{ value is pos<caret>itive }}", "pos", true),
        ("{% set valid = value is pos<caret> %}", "pos", true),
        ("{% if value <caret> %}", "", false),
        ("{# value is <caret> #}", "", false),
        ("{% if value is positive <caret> %}", "", false),
    ] {
        let (source, offset) = caret(with_caret);
        let expression = test_completion_at(
            &swlsp_parser_twig::parse(&source).root(),
            source.as_bytes(),
            offset,
        );
        assert_eq!(expression.is_some(), found, "{with_caret}");
        assert_eq!(
            expression.map(|e| e.name).unwrap_or_default(),
            prefix,
            "{with_caret}"
        );
    }
}

#[test]
fn types_tag_declarations_support_optional_multiline_and_escaped_types() {
    let source = r#"{% types {
    user: '\App\Entity\User',
    products?: 'array<App\\Entity\\Product>',
    "createdAt": 'DateTimeImmutable',
} %}"#;
    let declarations = types_tag_declarations(source.as_bytes());
    assert_eq!(declarations.len(), 3);
    assert_eq!(
        (declarations[0].name.as_str(), declarations[0].ty.as_str()),
        ("user", r"App\Entity\User")
    );
    assert!(!declarations[0].optional);
    assert_eq!(
        (declarations[1].name.as_str(), declarations[1].ty.as_str()),
        ("products", r"array<App\Entity\Product>")
    );
    assert!(declarations[1].optional);
    assert_eq!(
        (declarations[2].name.as_str(), declarations[2].ty.as_str()),
        ("createdAt", "DateTimeImmutable")
    );
    for declaration in &declarations {
        assert_eq!(declaration.name, &source[declaration.name_range]);
    }
}

#[test]
fn types_tag_declarations_include_documentation_comments() {
    let source = "{% types {
    ## Unique identifier.
    ## Used in generated markup.
    id: 'string',

    # A regular comment remains non-documentation.
    ## Whether several items can be open.
    multiple?: 'boolean',
} %}";
    let declarations = types_tag_declarations(source.as_bytes());
    assert_eq!(declarations.len(), 2);
    assert_eq!(
        declarations[0].documentation,
        "Unique identifier.\nUsed in generated markup."
    );
    assert_eq!(
        declarations[1].documentation,
        "Whether several items can be open."
    );
}

#[test]
fn types_tag_completion_and_class_references() {
    let (source, offset) = caret(
        r"{% types {
    user: 'App\\Ent<caret>ity\\User',
    products?: 'array<App\\Entity\\Product>',
} %}",
    );
    let bytes = source.as_bytes();
    let context = types_tag_completion_at(bytes, offset).expect("context");
    assert_eq!(context.prefix, r"App\Ent");
    assert_eq!(&source[context.range], r"App\\Entity\\User");
    let references = types_tag_class_references(bytes);
    assert_eq!(references.len(), 2);
    assert_eq!(references[0].name, r"App\Entity\User");
    assert_eq!(references[1].name, r"App\Entity\Product");
    for reference in &references {
        assert_eq!(reference.raw, &source[reference.range]);
    }
    let selected = types_tag_class_reference_at(bytes, source.find("Product").unwrap() as u32 + 2)
        .expect("selected");
    assert_eq!(selected.name, r"App\Entity\Product");
}

#[test]
fn types_tag_queries_ignore_comments_and_raw_bodies() {
    let source = r"{# {% types { fake: 'App\\Fake' } %} #}
{% raw %}{% types { raw: 'App\\Raw' } %}{% endraw %}
{% types { real: 'App\\Real' } %}";
    let declarations = types_tag_declarations(source.as_bytes());
    assert_eq!(declarations.len(), 1);
    assert_eq!(declarations[0].name, "real");
}

#[test]
fn enum_references_find_enum_and_enum_cases_first_arguments() {
    let source = r#"{{ enum('App\\Status') }}
{{ enum_cases("App\\Mode") }}
{{ enum(variable) }}
{{ other('App\\Ignored') }}"#;
    let root = swlsp_parser_twig::parse(source).root();
    let references = enum_references(&root);
    assert_eq!(references.len(), 2);
    assert_eq!(references[0].name, r"App\Status");
    assert_eq!(references[1].name, r"App\Mode");
    assert_eq!(&source[references[0].range], r"App\\Status");
    let literal = twigquery::nodes(&root, &[TWIG_LITERAL_STRING])[0].clone();
    assert_eq!(enum_reference_at(&literal), Some(references[0].clone()));
}

#[test]
fn escape_twig_class_name_cases() {
    assert_eq!(escape_twig_class_name(r"\App\Status"), r"App\\Status");
}

#[test]
fn hash_literals_stop_at_expressions_and_preserve_the_literal_ranges() {
    let source = r##"{% set criteria = {
        amount: (( -1.5 )), text: '🔎', items: [call([]), [id]|first, ({}), []],
        interpolated: "#{key}", computed: []|merge(ids), flag: not true, value
    } %}"##;
    let root = root_of("/app/test.twig", source);
    let hash = twigquery::iterate_nodes(&root, &[swlsp_parser_twig::syntax::TWIG_LITERAL_HASH])
        .next()
        .unwrap();
    let fields = literal_properties(&hash).unwrap();
    let (value, range) = fields["amount"].literal().unwrap();
    assert!(matches!(value, LiteralValue::Number { integer: false }));
    assert_eq!(&source[range], "-1.5");
    let (text, inner) = fields["text"].string().unwrap();
    assert_eq!(text, "🔎");
    assert_eq!(&source[inner], "🔎");
    assert_eq!(&source[fields["text"].literal().unwrap().1], "'🔎'");
    assert_eq!(
        &source[fields["items"].nested_collection_range().unwrap()],
        "{}"
    );
    for name in ["interpolated", "computed", "flag", "value"] {
        assert!(fields[name].literal().is_none(), "{name}");
    }
}

#[test]
fn literal_resolver_keeps_reference_and_numeric_token_ranges_separate() {
    let source = r#"{% set tooBig = -9223372036854775808 %}
        {% set rows = {z: tooBig, a: 1e+2} %}
        {% set payload = {items: rows, maximum: +9223372036854775807} %}"#;
    let root = root_of("/app/test.twig", source);
    let hash = twigquery::iterate_nodes(&root, &[swlsp_parser_twig::syntax::TWIG_LITERAL_HASH])
        .last()
        .unwrap();
    let fields = literal_properties(&hash).unwrap();
    let literals = LiteralResolver(crate::inference::set_index(&root));
    let maximum = literals.resolve(&fields["maximum"]).unwrap();
    assert!(matches!(
        maximum.value,
        LiteralValue::Number { integer: true }
    ));
    assert_eq!(&source[maximum.range], "+9223372036854775807");
    let rows = literals.resolve(&fields["items"]).unwrap();
    let float = |value: &LiteralValue| matches!(value, LiteralValue::Number { integer: false });
    let item = literals
        .first_matching_item(&rows, float, || false)
        .unwrap();
    assert_eq!(&source[item.range], "rows");
    assert_eq!(&source[item.source_range()], "-9223372036854775808");
    assert!(
        literals
            .first_matching_item(&rows, float, || true)
            .is_none()
    );
}

#[test]
fn direct_hash_value_completion_preserves_delimiters_and_avoids_expressions() {
    use HashValueKind::*;
    let at = |source: &str| {
        let (source, offset) = caret(source);
        let root = root_of("x.twig", &source);
        assert_eq!(root.text().to_string(), source);
        hash_value_completion_at(&root, offset).map(|position| {
            (
                position.name,
                position.kind,
                source[position.range].to_owned(),
            )
        })
    };
    for (source, kind, text) in [
        ("{% set row = {key: <caret>}", Empty, ""),
        ("{% set row = {'key': <caret>", Empty, ""),
        ("{% set row = {'key': tr<caret>ue} %}", Bare, "true"),
        ("{% set row = {key: tr<caret>} %}", Bare, "tr"),
        ("{% set row = {key: 2<caret>} %}", Bare, "2"),
        (
            "{% set row = {key: '<caret>'} %}",
            Quoted {
                quote: '\'',
                closed: true,
            },
            "",
        ),
        (
            r#"{% set row = {key: "👋<caret>abc"} %}"#,
            Quoted {
                quote: '"',
                closed: true,
            },
            "👋abc",
        ),
        (
            "{% set row = {key: 'dr<caret>} %}",
            Quoted {
                quote: '\'',
                closed: false,
            },
            "dr",
        ),
        ("{% set row = {key: [<caret>]} %}", ArrayElement, ""),
        (
            "{% set row = {key: [{id: x}, <caret>]} %}",
            ArrayElement,
            "",
        ),
    ] {
        assert_eq!(
            at(source),
            Some(("key".into(), kind, text.into())),
            "{source}"
        );
    }
    for value in [
        "hook.a<caret>",
        "fn('<caret>')",
        "fn(<caret>)",
        "'<caret>'|upper",
        "a ~ 'b<caret>'",
        "[<caret>{}]",
        "['<caret>']",
        "ok ? a<caret> : b",
        r#""hi #{value}<caret>""#,
    ] {
        assert_eq!(
            at(&format!("{{% set row = {{key: {value}}} %}}")),
            None,
            "{value}"
        );
    }
    assert_eq!(at("{% set row = {(field): <caret>} %}"), None);
}

#[test]
fn filter_value_list_positions_are_direct_and_use_the_owning_hash() {
    for (marked, expected) in [
        (
            "{% set c = {filter:[{type:'equalsAny',field:'name',value:['first', 'dr<caret>aft']}] } %}",
            Some("draft"),
        ),
        (
            "{% set c = {filter:[{field:'name',value:[<caret>]}] } %}",
            Some(""),
        ),
        (
            "{% set c = {filter:[{field:'name',value:['dr<caret>",
            Some("dr"),
        ),
        (
            "{% set c = {filter:[{field:'name',value:[nested('<caret>')]}]} %}",
            None,
        ),
        (
            "{% set c = {filter:[{field:'name',value:[['<caret>']]}]} %}",
            None,
        ),
        (
            "{% set c = {filter:[{field:'name',value:['<caret>' ~ suffix]}]} %}",
            None,
        ),
    ] {
        let (source, offset) = caret(marked);
        let root = root_of("filter.twig", &source);
        assert_eq!(root.text().to_string(), source);
        let actual=hash_value_or_item_at(&root,offset).map(|pos|{
            assert!(pos.array_item);
            assert_eq!(pos.name,"value");
            assert_eq!(pos.known_properties().unwrap()["field"].string().unwrap().0,"name");
            let (_,steps)=pos.hash_path().unwrap();
            assert!(matches!(steps.as_slice(),[LiteralStep::Key(name),LiteralStep::Element] if name=="filter"));
            &source[pos.range]
        });
        assert_eq!(actual, expected, "{marked}");
    }
}
