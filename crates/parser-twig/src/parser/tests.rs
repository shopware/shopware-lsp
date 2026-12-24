use swlsp_syntax::{SyntaxNode, SyntaxNodeExt as _, debug_tree};

use super::*;

fn find_nodes(root: &SyntaxNode, kind: Kind) -> Vec<SyntaxNode> {
    root.descendants()
        .filter(|node| node.kind() == kind)
        .collect()
}

/// Parses `source`, asserting losslessness and no errors.
fn parse_clean(source: &str) -> SyntaxNode {
    let result = parse(source);
    let root = result.root();
    assert!(
        result.errors.is_empty(),
        "unexpected errors for {source:?}: {:?}\n{}",
        result.errors,
        debug_tree(&root)
    );
    assert_eq!(root.text().to_string(), source, "lossless violated");
    root
}

fn first_word(node: &SyntaxNode) -> String {
    node.children_with_tokens()
        .filter_map(|element| element.into_token())
        .find(|token| token.kind() == TK_WORD)
        .map(|token| token.text().to_owned())
        .unwrap_or_default()
}

#[test]
fn adjacent_hash_closers_belong_to_their_own_literals() {
    let source = "{% set criteria = {associations: {cover: {media: {}}}, limit: 1} %}
{% do services.store.search('product', {associations: {cover: {}}}) %}
{% return {result: {items: rows}} %}";
    let root = parse_clean(source);
    let hashes = find_nodes(&root, TWIG_LITERAL_HASH);
    assert_eq!(hashes.len(), 9);
    for hash in hashes {
        let close = hash.child_token_of_kind(TK_CLOSE_CURLY).unwrap();
        assert_eq!(close.text(), "}");
        assert_eq!(hash.text_range().end(), close.text_range().end());
    }
    assert_eq!(find_nodes(&root, TWIG_LITERAL_HASH_PAIR).len(), 8);
}

#[test]
fn output_delimiters_follow_hashes_and_preserve_trimming() {
    for (source, kind, delimiter) in [
        ("{{ value }}", TK_CLOSE_CURLY_CURLY, "}}"),
        ("{{{label: '}}'}}}", TK_CLOSE_CURLY_CURLY, "}}"),
        ("{{ {a: {b: 1}}}}", TK_CLOSE_CURLY_CURLY, "}}"),
        ("{{- {a: {b: 1}}-}}", TK_MINUS_CLOSE_CURLY_CURLY, "-}}"),
        ("{{~ {a: {b: 1}}~}}", TK_TILDE_CLOSE_CURLY_CURLY, "~}}"),
        (r##"{{ "#{ {a: 1}}" }}"##, TK_CLOSE_CURLY_CURLY, "}}"),
    ] {
        let root = parse_clean(source);
        let output = find_nodes(&root, TWIG_VAR).pop().unwrap();
        let close = output.child_token_of_kind(kind).unwrap();
        assert_eq!(close.text(), delimiter);
        assert_eq!(u32::from(close.text_range().end()) as usize, source.len());
    }
}

#[test]
fn incomplete_hashes_recover_at_the_next_output() {
    for source in [
        "{% set data = {a: {b: 1} %}{{ next }}",
        "{{ {a: {b: }} }}{{ next }}",
        "{{ value } }{{ next }}",
        "{{ value extra }}{{ next }}",
    ] {
        let result = parse(source);
        assert_eq!(result.root().text().to_string(), source);
        assert!(!result.errors.is_empty(), "{source}");
        let outputs = find_nodes(&result.root(), TWIG_VAR);
        assert_eq!(outputs.last().unwrap().text().to_string(), "{{ next }}");
        if source.contains("extra") {
            assert_eq!(outputs[0].text().to_string(), "{{ value extra }}");
        }
    }
}

#[test]
fn shopware_foreach_has_twig_loop_bindings_and_optional_else() {
    let source = "{%- foreach hook.items as id => item -%}{% if item.skip %}{% continue %}{% endif %}{% foreach item.rows as row %}{% break 2 %}{% endforeach %}{% else %}{% return %}{% endforeach %}{% return hook.page %}";
    let root = parse_clean(source);
    let headers = find_nodes(&root, TWIG_FOR_BLOCK);
    assert_eq!(headers.len(), 2);
    let names = |header: &SyntaxNode| {
        crate::query::loop_targets(header)
            .map(|n| first_word(&n))
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&headers[0]), ["id", "item"]);
    assert_eq!(names(&headers[1]), ["row"]);
    assert_eq!(find_nodes(&root, TWIG_FOR_ELSE_BLOCK).len(), 1);
    assert_eq!(find_nodes(&root, SHOPWARE_LOOP_CONTROL).len(), 2);
    let returns = find_nodes(&root, SHOPWARE_RETURN);
    assert_eq!(returns.len(), 2);
    assert!(returns[0].first_child().is_none());
    assert_eq!(returns[1].first_child().unwrap().kind(), TWIG_EXPRESSION);
    for end in 0..=source.len() {
        let prefix = &source[..end];
        assert_eq!(parse(prefix).root().text().to_string(), prefix);
    }
}

#[test]
fn incomplete_foreach_recovers_at_the_next_statement() {
    for header in [
        "foreach",
        "foreach rows as",
        "foreach rows as key =>",
        "foreach as row",
    ] {
        let source =
            format!("{{% {header} %}}{{% return hook.page %}}{{% endforeach %}}{{{{ other }}}}");
        let result = parse(&source);
        assert_eq!(result.root().text().to_string(), source);
        assert!(!result.errors.is_empty());
        assert_eq!(find_nodes(&result.root(), SHOPWARE_RETURN).len(), 1);
        assert_eq!(find_nodes(&result.root(), TWIG_VAR).len(), 1);
    }
}

#[test]
fn shopware_script_macro_is_lossless_even_while_typing() {
    let source = "{% sw_macro_function price(item) %}{{ item.price }}{% end_sw_macro_function %}";
    let root = parse_clean(source);
    assert_eq!(find_nodes(&root, TWIG_MACRO).len(), 1);
    for source in [
        "{% sw_macro_function price(",
        "{% sw_macro_function price(item) %}{{ item.",
    ] {
        let root = parse(source).root();
        assert_eq!(root.text().to_string(), source);
        assert_eq!(find_nodes(&root, TWIG_MACRO).len(), 1);
    }
}

#[test]
fn root_parses_plain_text_losslessly() {
    let root = parse_clean("hello world");
    // Plain text is wrapped in an HTML_TEXT node by the real grammar.
    let want = "ROOT@0..11\n  HTML_TEXT@0..11\n    TK_WORD@0..5 \"hello\"\n    TK_WHITESPACE@5..6 \" \"\n    TK_WORD@6..11 \"world\"";
    assert_eq!(debug_tree(&root), want);
}

#[test]
fn parse_empty() {
    let root = parse_clean("");
    assert_eq!(debug_tree(&root), "ROOT@0..0");
}

#[test]
fn quoted_html_attribute_may_contain_greater_than() {
    let root = parse_clean(r#"<button data-action="click->live#emit"></button>"#);
    let attributes = find_nodes(&root, HTML_ATTRIBUTE);
    assert_eq!(attributes.len(), 1);
    assert_eq!(
        attributes[0].text().to_string(),
        r#" data-action="click->live#emit""#
    );
}

#[test]
fn quoted_html_attribute_may_contain_less_than() {
    let root = parse_clean(r#"<sw-button :disabled="selection.length < 1" data-label="a<!--b" />"#);
    let strings: Vec<_> = find_nodes(&root, HTML_STRING_INNER)
        .iter()
        .map(|node| node.text().to_string())
        .collect();
    assert_eq!(strings, ["selection.length < 1", "a<!--b"]);
}

#[test]
fn vue_html_attribute_names_include_arguments_and_modifiers() {
    let root = parse_clean(
        r#"<sw-card :title.sync="title" v-bind:count.number="count" @save.stop="save" v-on:close.once="close" #footer />"#,
    );
    let names: Vec<_> = find_nodes(&root, HTML_ATTRIBUTE)
        .iter()
        .map(first_word)
        .collect();
    assert_eq!(
        names,
        [
            ":title.sync",
            "v-bind:count.number",
            "@save.stop",
            "v-on:close.once",
            "#footer"
        ]
    );
}

#[test]
fn html_attribute_names_reclassify_twig_keywords() {
    let root = parse_clean(
        r#"<th :style="{ width: column.width }" @click="select($event)" block="name" v-bind:for="value"></th>"#,
    );
    let names: Vec<_> = find_nodes(&root, HTML_ATTRIBUTE)
        .iter()
        .map(first_word)
        .collect();
    assert_eq!(names, [":style", "@click", "block", "v-bind:for"]);
}

#[test]
fn parser_predicates() {
    let source = "{%- if";
    let tokens = lexer::lex(source);
    assert_eq!(
        tokens.iter().map(|token| token.kind).collect::<Vec<_>>(),
        [TK_CURLY_PERCENT_MINUS, TK_WHITESPACE, TK_IF]
    );
    let p = new_parser(tokens);
    assert!(p.at_twig_block_open());
    assert!(!p.at_twig_var_open());
    assert!(!p.at_twig_comment_open());
    assert!(p.at_twig_tag(TK_IF));
    assert!(!p.at_twig_tag(TK_ENDIF));
}

#[test]
fn component_block_accepts_quoted_name() {
    let root = parse_clean("{% component 'Alert' with {message: 'Hi'} %}Hello{% endcomponent %}");
    assert_eq!(find_nodes(&root, TWIG_COMPONENT_STARTING_BLOCK).len(), 1);
    assert!(find_nodes(&root, TWIG_LITERAL_STRING).len() >= 2);
}

#[test]
fn component_only_belongs_to_the_starting_block() {
    for source in [
        "{% component 'Alert' only %}{% endcomponent %}",
        "{% component 'Alert' with {message: value} only %}{% endcomponent %}",
    ] {
        let root = parse_clean(source);
        let header = find_nodes(&root, TWIG_COMPONENT_STARTING_BLOCK)
            .pop()
            .unwrap();
        assert!(header.child_token_of_kind(TK_ONLY).is_some());
    }
    let source = "{% component 'Alert' only";
    let root = parse(source).root();
    assert_eq!(root.text().to_string(), source);
    assert_eq!(find_nodes(&root, TWIG_COMPONENT_STARTING_BLOCK).len(), 1);
}

#[test]
fn function_call_accepts_modern_colon_named_arguments() {
    for source in [
        "{{ include('card.html.twig', with_context: false) }}",
        "{{ include('card.html.twig', with_context = false) }}",
        "{{ component('Alert', props: {title: message}) }}",
        "{{ component('Alert', props = {title: message}) }}",
    ] {
        let root = parse_clean(source);
        assert_eq!(find_nodes(&root, TWIG_NAMED_ARGUMENT).len(), 1, "{source}");
    }
}

#[test]
fn incomplete_named_component_props_keep_the_hash_key() {
    let source = "{{ component('Alert', props: { tit";
    let root = parse(source).root();
    assert_eq!(root.text().to_string(), source);
    assert_eq!(
        first_word(&find_nodes(&root, TWIG_NAMED_ARGUMENT)[0]),
        "props"
    );
    assert_eq!(
        first_word(&find_nodes(&root, TWIG_LITERAL_HASH_KEY)[0]),
        "tit"
    );
}

// -- regressions ---------------------------------------------------------------

/// Raw-text elements followed by an unknown twig-open that recovers to EOF
/// must not panic (totality invariant).
#[test]
fn parse_raw_text_eof_totality() {
    for input in [
        "<script<{%",
        "<style </ {% ",
        "<textarea for {{~",
        "<style ] {%- ",
        "<script>{%",
        "<title x {%",
    ] {
        let result = parse(input);
        assert_eq!(result.root().text().to_string(), input, "lossless broken");
    }
}

#[test]
fn parse_twig_control_flow_in_html_attributes() {
    let root = parse_clean(r#"<element {% if enabled %}foo="yes"{% endif %} {{ attributes }}/>"#);
    let in_attribute_list = |kind: Kind| {
        root.descendants().any(|node| {
            node.kind() == kind
                && node
                    .parent()
                    .is_some_and(|parent| parent.kind() == HTML_ATTRIBUTE_LIST)
        })
    };
    assert!(in_attribute_list(TWIG_IF), "{}", debug_tree(&root));
    assert!(in_attribute_list(TWIG_VAR), "{}", debug_tree(&root));
}

#[test]
fn parse_twig_documentation_comments_on_bindings() {
    let source = r"{% types {
    ## The user displayed by the page.
    user?: 'App\\User',
} %}
{% set
    ## The user's given name.
    first_name,
    ## The user's family name.
    last_name
    = user.first_name, user.last_name
%}
{% for
    ## The product identifier.
    product_id,
    ## The product for the current iteration.
    product
    in products
%}{% endfor %}
{% macro input(
    ## The HTML field name.
    name,
    ## The initial field value.
    value = null,
) %}{% endmacro %}";
    let root = parse_clean(source);
    assert_eq!(find_nodes(&root, TWIG_COMMENT).len(), 6);
}

// -- fuzz seeds --------------------------------------------------------------

const NASTY_SEEDS: &[&str] = &[
    "",
    "{",
    "{%",
    "{{",
    "{#",
    "{% block",
    "{% block a %}",
    "{{ a b c",
    "<",
    "</",
    r#"<div class="{{ x }}">"#,
    "<a href='{{ '}}'>",
    r#"{{ "a\"b'c" }}"#,
    "#{",
    r##"{{ "#{name}" }}"##,
    "<!--",
    "<!",
    "\r\n\r\n{%- if -%}\r\n",
    "{% ééé %}",
    "\u{1F600}\u{1F4A9}<{{ }}",
    "{{{{{{{{{{{{{{{{",
    "{%%%%%%%%%%%%%%%%",
    "<a<b<c<d<e<f<g<h",
    "{% component 'x' with { a: { b: [1, 2",
    "twig:foo:bar:baz",
    "{{(A,",
    "<script<{%",
    "<style </ {% ",
    "<style ] {%- ",
    "{{(a,}}",
];

#[test]
fn nasty_seeds_are_lossless_with_valid_error_ranges() {
    for source in NASTY_SEEDS {
        let result = parse(source);
        assert_eq!(
            result.root().text().to_string(),
            *source,
            "lossless invariant broken"
        );
        let length = source.len() as u32;
        for error in &result.errors {
            assert!(
                error.range.start() <= error.range.end() && u32::from(error.range.end()) <= length,
                "invalid error range {:?} for {source:?}",
                error.range
            );
        }
        let _ = result.debug_dump();
    }
}

/// Every prefix of a realistic template parses losslessly (incomplete input
/// while typing).
#[test]
fn every_prefix_is_lossless() {
    let source = r#"{% sw_extends '@Storefront/base.html.twig' %}
{% block content %}
    {% set data = {associations: {cover: {media: {}}}} %}
    <sw-card v-bind:item-id="item.id">{{ total-discount-1 }}</sw-card>
    {% set codes = ['a', # code
        value|replace({'\\': ''})] %}
    {{ {nested: {title: '🛒'}}}}
    <div class="card {{ cls|default('x') }}" {% if a %}data-a="1"{% endif %}>
        {{ "Hello #{name}"|trans({'%n%': n}) }}
        {# ludtwig-ignore rule-a #}
        {% for item in items|filter(i => i.active) %}{{ item.label }}{% else %}-{% endfor %}
        <script>var a = "</div>";</script>
    </div>
{% endblock %}"#;
    for end in (0..=source.len()).filter(|&index| source.is_char_boundary(index)) {
        let prefix = &source[..end];
        assert_eq!(parse(prefix).root().text().to_string(), prefix);
    }
}

#[test]
fn null_safe_accessor_is_an_accessor() {
    let source = "{{ a?.b.c }}{{ a ?. b() }}{{ a ? b : c }}{{ a?. }}";
    let parse = crate::parse(source);
    assert_eq!(parse.root().text().to_string(), source);
    let accessors = parse
        .root()
        .descendants()
        .filter(|node| node.kind() == crate::syntax::TWIG_ACCESSOR)
        .count();
    let conditionals = parse
        .root()
        .descendants()
        .filter(|node| node.kind() == crate::syntax::TWIG_CONDITIONAL_EXPRESSION)
        .count();
    // The incomplete `a?.` still is an accessor, with an error.
    assert_eq!((accessors, conditionals), (4, 1));
}

#[test]
fn a_closing_tag_inside_a_branch_does_not_end_the_branch() {
    // Shopware wraps an opening tag and its closing tag in separate `if`s;
    // the closing tag closes nothing in its branch, and the blocks must
    // still end at their own `endblock`.
    let source = "{% block a %}\n<div>\n{% if x %}<div class=\"b\">{% endif %}\n<p>text</p>\n{% if x %}</div>{% endif %}\n</div>\n{% endblock %}\n{% block c %}{% endblock %}\n";
    let parse = crate::parse(source);
    assert_eq!(parse.root().text().to_string(), source);
    let blocks: Vec<(String, String)> = parse
        .root()
        .descendants()
        .filter(|node| node.kind() == crate::syntax::TWIG_BLOCK)
        .map(|node| {
            let text = node.text().to_string();
            let text = text.trim();
            (text[..16].to_owned(), text[text.len() - 14..].to_owned())
        })
        .collect();
    assert_eq!(
        blocks,
        [
            ("{% block a %}\n<d".to_owned(), "{% endblock %}".to_owned()),
            ("{% block c %}{% ".to_owned(), "{% endblock %}".to_owned()),
        ]
    );
    // The stray closing tag is the only structural error.
    let messages: Vec<String> = parse.errors.iter().map(|error| error.to_string()).collect();
    assert_eq!(messages.len(), 2, "{messages:?}");
    assert!(
        messages
            .iter()
            .any(|message| message.contains("closes no element")),
        "{messages:?}"
    );
    // A stray closing tag with no Twig around it is kept as well, and a
    // closing tag of an open ancestor still closes it.
    for (source, unclosed) in [("<span>text</div></span>", 0), ("<div><span>text</div>", 1)] {
        let parse = crate::parse(source);
        assert_eq!(parse.root().text().to_string(), source);
        let unclosed_spans = parse
            .errors
            .iter()
            .filter(|error| error.to_string().contains("</span> ending tag"))
            .count();
        assert_eq!(unclosed_spans, unclosed, "{source}");
    }
}

#[test]
fn compact_subtraction_keeps_names_and_whitespace_control_separate() {
    let root =
        parse_clean("{% set price=price-calc_discount-%}{{- (cart.total-cart.discount)-1-}}");
    let names = find_nodes(&root, TWIG_LITERAL_NAME)
        .iter()
        .map(first_word)
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        [
            "price",
            "price",
            "calc_discount",
            "cart",
            "total",
            "cart",
            "discount"
        ]
    );
    assert_eq!(find_nodes(&root, TWIG_BINARY_EXPRESSION).len(), 3);
    parse_clean("{{ amount--1 }}{{ a b-and b b-or c b-xor d }}");
}

#[test]
fn hyphenated_markup_and_directives_still_have_single_name_tokens() {
    let root = parse_clean(
        r#"{# ludtwig-ignore rule-a #}
<sw-card><sw-card-inner v-bind:product-id.sync="id" #slot-name data-id=cart-item>
<twig:my-component /></sw-card-inner></sw-card>"#,
    );
    for (kind, expected) in [
        (
            HTML_STARTING_TAG,
            vec!["sw-card", "sw-card-inner", "twig:my-component"],
        ),
        (HTML_ENDING_TAG, vec!["sw-card-inner", "sw-card"]),
        (
            HTML_ATTRIBUTE,
            vec!["v-bind:product-id.sync", "#slot-name", "data-id"],
        ),
        (LUDTWIG_DIRECTIVE_RULE_LIST, vec!["rule-a"]),
    ] {
        let names = find_nodes(&root, kind)
            .iter()
            .map(|node| {
                node.child_token_of_kind(TK_TWIG_COMPONENT_NAME)
                    .map_or_else(|| first_word(node), |token| token.text().to_owned())
            })
            .collect::<Vec<_>>();
        assert_eq!(names, expected);
    }
    let invalid = "<sw-card><sw-card-inner></sw-card></sw-card-inner>";
    let parsed = parse(invalid);
    assert_eq!(parsed.root().text().to_string(), invalid);
    assert!(!parsed.errors.is_empty());
}

#[test]
fn inline_comments_do_not_create_items_or_hide_missing_commas() {
    let root = parse_clean(
        "{% set codes = [#first\r\n 'AS', # ignore ] {{ fake }}\n 'WKS' # last\n] %}
         {% do save(#payload
             {codes: codes, #ignored
              label: '#literal' # before comma
              ,}, [ # empty
              ], # trailing
         ) %}",
    );
    assert_eq!(find_nodes(&root, TWIG_COMMENT).len(), 8);
    assert_eq!(find_nodes(&root, TWIG_LITERAL_HASH_PAIR).len(), 2);
    assert!(find_nodes(&root, TWIG_VAR).is_empty());
    let arrays = find_nodes(&root, TWIG_LITERAL_ARRAY_INNER);
    assert_eq!(arrays.len(), 2);
    assert_eq!(crate::query::list_items(&arrays[0]).count(), 2);
    assert_eq!(crate::query::list_items(&arrays[1]).count(), 0);

    let expression =
        parse_clean("{% set total = # before\n price # left\n - # right\n tax # after\n %}");
    assert_eq!(find_nodes(&expression, TWIG_BINARY_EXPRESSION).len(), 1);
    assert_eq!(find_nodes(&expression, TWIG_COMMENT).len(), 4);

    let invalid = "{{ [1 # no separator\n 2] }}";
    let parsed = parse(invalid);
    assert_eq!(parsed.root().text().to_string(), invalid);
    assert!(!parsed.errors.is_empty());
}

#[test]
fn string_escapes_pair_backslashes_before_quotes_and_interpolation() {
    let root = parse_clean(
        r##"{% set clean = data|replace({'\\': ''}) %}
{% do save('it\'s', "a\\", "b\\\"c", "\ ", "\#{literal}", '#{literal}', "\\#{name}") %}"##,
    );
    assert_eq!(find_nodes(&root, TWIG_DO).len(), 1);
    let values = find_nodes(&root, TWIG_LITERAL_STRING)
        .iter()
        .map(|node| crate::query::string_value(node).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        values,
        [
            r"\\",
            "",
            r"it\'s",
            r"a\\",
            r#"b\\\"c"#,
            r"\ ",
            r"\#{literal}",
            "#{literal}",
            r"\\#{name}"
        ]
    );
    assert_eq!(
        find_nodes(&root, TWIG_LITERAL_STRING_INTERPOLATION).len(),
        1
    );
}

#[test]
fn shopware_tags_handle_inline_comments_and_mismatched_macro_endings() {
    let root = parse_clean(
        "{% return # empty\n %}{% foreach # iter\n rows as key # arrow\n => row %}{% endforeach %}",
    );
    assert_eq!(find_nodes(&root, SHOPWARE_RETURN).len(), 1);
    assert_eq!(find_nodes(&root, TWIG_FOR).len(), 1);

    let missing_iter = "{% foreach # comment\n as row %}{% endforeach %}";
    let parsed = parse(missing_iter);
    assert_eq!(parsed.root().text().to_string(), missing_iter);
    assert!(
        parsed
            .errors
            .iter()
            .any(|e| e.message().contains("foreach iterable"))
    );

    let broken_list = "{{ [ # comment\n ) ] }}";
    let parsed = parse(broken_list);
    assert_eq!(parsed.root().text().to_string(), broken_list);
    let comma_errors = parsed
        .errors
        .iter()
        .filter(|e| e.message().contains("expected ,"))
        .count();
    assert_eq!(comma_errors, 1, "{:?}", parsed.errors);

    let mismatched_sw = "{% sw_macro_function f() %}x{% endmacro %}";
    let parsed = parse(mismatched_sw);
    assert_eq!(parsed.root().text().to_string(), mismatched_sw);
    assert!(
        parsed
            .errors
            .iter()
            .any(|e| e.message().contains("end_sw_macro_function"))
    );

    let mismatched_std = "{% macro f() %}x{% end_sw_macro_function %}";
    let parsed = parse(mismatched_std);
    assert_eq!(parsed.root().text().to_string(), mismatched_std);
    assert!(
        parsed
            .errors
            .iter()
            .any(|e| e.message().contains("endmacro"))
    );
}
