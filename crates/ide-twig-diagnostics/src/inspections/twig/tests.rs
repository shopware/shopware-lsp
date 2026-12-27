//! Tests of the Twig versioning, translation and template inspections.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use crate::diagnostics::{
    TWIG_BLOCK_REDUNDANT_OVERRIDE_CODE, TWIG_VERSIONING_COMMENT_MISSING_CODE,
    TWIG_VERSIONING_OUTDATED_CODE, TwigVersioningAnalyzer, TwigVersioningPayload,
};
use serde_json::Value;
use swlsp_lsp::{
    Context, DocumentSnapshot, FixContext, ProblemDefinition, QuickFix, RewriteQuickFix,
    TextDocument,
};
use swlsp_lsp_protocol as protocol;
use swlsp_rewrite::ElementHandle;
use swlsp_store::{Indexer, ParsedFile};
use swlsp_twig::{TwigIndexer, VersioningService};

use super::translation::{AddTranslationFix, AddTranslationPayload};
use super::versioning::{
    TWIG_BLOCK_DIFF_FIX_ID, TWIG_PARENT_DELEGATION_FIX_ID, TWIG_VERSION_COMMENT_FIX_ID,
    TwigParentDelegationFix, TwigVersionCommentFix,
};
use super::{new_template, new_translation_inspections, new_twig_versioning};
use crate::inspections::test_support::{
    Combined, StaticDocumentResolver, check_diagnostics, check_fix, fix_context, quick_fix_with_id,
};

fn s(path: &Path) -> String {
    swlsp_uriutil::filepath::from_slash(&path.to_string_lossy())
}

fn index_file(indexer: &dyn Indexer, path: &str, source: &str) {
    indexer
        .index(&ParsedFile::new(path, source.as_bytes().to_vec()))
        .unwrap();
}

const UPSTREAM: &str = "src/Storefront/Resources/views/storefront/page/example.html.twig";
const PLUGIN: &str = "custom/plugins/Example/src/Resources/views/storefront/page/example.html.twig";

fn versioning_fixture(block: &str, version: &str) -> (tempfile::TempDir, Arc<VersioningService>) {
    let root = tempfile::tempdir().unwrap();
    let index = Arc::new(TwigIndexer::new(root.path().join("cache"), None).unwrap());
    index_file(index.as_ref(), &s(&root.path().join(UPSTREAM)), block);
    let service = Arc::new(VersioningService::new(
        &s(root.path()),
        Some(index),
        version,
    ));
    (root, service)
}

/// A fix context carrying only the document, diagnostic code and fix payload.
fn bare_fix_context(document: Arc<TextDocument>, code: &str, payload: Value) -> FixContext {
    let root = document.root().unwrap();
    let anchor = ElementHandle::new(
        document.uri.clone(),
        document.version,
        document.language.unwrap(),
        root,
    );
    FixContext {
        document,
        diagnostic: protocol::Diagnostic {
            code: Some(Value::String(code.to_owned())),
            ..protocol::Diagnostic::default()
        },
        anchor,
        problem_payload: None,
        fix_payload: Some(payload),
        documents: Arc::new(StaticDocumentResolver::default()),
    }
}

fn content_payload() -> Value {
    serde_json::to_value(TwigVersioningPayload {
        block_name: "content".into(),
        ..TwigVersioningPayload::default()
    })
    .unwrap()
}

#[test]
fn twig_version_comment_fix_adds_and_updates_comment() {
    let (root, service) = versioning_fixture("{% block content %}upstream{% endblock %}", "6.7.2");
    let current = s(&root.path().join(PLUGIN));
    let cases = [
        (
            "{% sw_extends '@Storefront/storefront/page/example.html.twig' %}\n{% block content %}local{% endblock %}",
            TWIG_VERSIONING_COMMENT_MISSING_CODE,
            "Shopware: Add Twig block version comment",
        ),
        (
            "{% sw_extends '@Storefront/storefront/page/example.html.twig' %}\n{# shopware-block: deadbeef@6.6.0.0 #}\n{% block content %}local{% endblock %}",
            TWIG_VERSIONING_OUTDATED_CODE,
            "Shopware: Update Twig block version comment",
        ),
    ];
    for (source, code, title) in cases {
        let document = Arc::new(TextDocument::new(
            swlsp_uriutil::file_uri(&current),
            source,
            3,
        ));
        let context = bare_fix_context(document, code, content_payload());
        let fix = TwigVersionCommentFix {
            versioning: Some(service.clone()),
        };
        let presentation = fix
            .present(&Context::background(), &context)
            .unwrap()
            .expect("available");
        assert_eq!(presentation.title, title);
        let plan = fix.build(&Context::background(), &context).unwrap();
        assert_eq!(plan.documents.len(), 1);
        let updated = plan.documents[0].apply().unwrap();
        assert!(updated.contains("{# shopware-block: "), "{updated}");
        assert!(updated.contains("@6.7.2 #}"), "{updated}");
        assert!(!updated.contains("deadbeef"), "{updated}");
        let parsed = swlsp_twig::parse_twig(&current, &updated);
        assert!(parsed.blocks["content"].version_comment.is_some());
    }
}

#[test]
fn twig_versioning_inspection_declares_opt_in_missing_rule_and_bound_actions() {
    let (root, service) = versioning_fixture("{% block content %}upstream{% endblock %}", "6.7.2");
    let inspection = new_twig_versioning(Some(service));
    let definition = inspection.definition();
    let find = |id: &str| -> ProblemDefinition {
        definition
            .problems
            .iter()
            .find(|problem| problem.id.as_str() == id)
            .cloned()
            .unwrap()
    };
    let missing = find(TWIG_VERSIONING_COMMENT_MISSING_CODE);
    let redundant = find(TWIG_BLOCK_REDUNDANT_OVERRIDE_CODE);
    assert!(missing.disabled_by_default);
    assert_eq!(
        redundant.default_severity,
        protocol::DiagnosticSeverity::HINT
    );
    assert!(!redundant.disabled_by_default);

    let (_, problems) = check_diagnostics(
        inspection.as_ref(),
        &swlsp_uriutil::file_uri(&s(&root.path().join(PLUGIN))),
        "{% sw_extends '@Storefront/storefront/page/example.html.twig' %}\n{% block {|twig.versioning.comment_missing:content|} %}local{% endblock %}",
    );
    assert_eq!(problems[0].fixes.len(), 1);
    assert_eq!(
        problems[0].fixes[0].id.as_str(),
        TWIG_VERSION_COMMENT_FIX_ID
    );
}

#[test]
fn twig_versioning_inspection_binds_parent_delegation_fix() {
    let block = "{% block content %}same{% endblock %}";
    let (root, service) = versioning_fixture(block, "");
    let inspection = new_twig_versioning(Some(service));
    let (_, problems) = check_diagnostics(
        inspection.as_ref(),
        &swlsp_uriutil::file_uri(&s(&root.path().join(PLUGIN))),
        "{% sw_extends '@Storefront/storefront/page/example.html.twig' %}\n{% block {|twig.block.redundant_override:content|} %}same{% endblock %}",
    );
    assert_eq!(problems[0].fixes.len(), 1);
    assert_eq!(
        problems[0].fixes[0].id.as_str(),
        TWIG_PARENT_DELEGATION_FIX_ID
    );
}

#[test]
fn twig_parent_delegation_fix_replaces_body_and_removes_version_comment() {
    let block = "{% block content %}\n    <div>same</div>\n{% endblock %}";
    let (root, service) = versioning_fixture(block, "6.7.2");
    let path = s(&root.path().join(PLUGIN));
    let source = format!(
        "{{% sw_extends '@Storefront/storefront/page/example.html.twig' %}}\n{{# shopware-block: deadbeef@6.6.0.0 #}}\n{block}"
    );
    let document = Arc::new(TextDocument::new(
        swlsp_uriutil::file_uri(&path),
        &source,
        7,
    ));
    let context = bare_fix_context(
        document,
        TWIG_BLOCK_REDUNDANT_OVERRIDE_CODE,
        content_payload(),
    );
    let fix = TwigParentDelegationFix {
        versioning: Some(service.clone()),
    };
    let presentation = fix
        .present(&Context::background(), &context)
        .unwrap()
        .expect("available");
    assert_eq!(
        presentation.title,
        "Shopware: Delegate Twig block to parent"
    );
    assert!(presentation.preferred);

    let plan = fix.build(&Context::background(), &context).unwrap();
    assert_eq!(plan.documents.len(), 1);
    let updated = plan.documents[0].apply().unwrap();
    assert_eq!(
        updated,
        "{% sw_extends '@Storefront/storefront/page/example.html.twig' %}\n{% block content %}\n    {{ parent() }}\n{% endblock %}"
    );
    let parsed = swlsp_twig::parse_twig(&path, &updated);
    assert!(parsed.blocks["content"].version_comment.is_none());

    let analyzer = TwigVersioningAnalyzer::new(Some(service));
    let after = Arc::new(TextDocument::new(
        swlsp_uriutil::file_uri(&path),
        &updated,
        8,
    ));
    let problems =
        crate::diagnostics::ProblemAnalyzer::analyze(&analyzer, &Context::background(), &after)
            .unwrap();
    assert!(problems.is_empty(), "{problems:?}");
}

#[test]
fn twig_parent_delegation_fix_rejects_stale_content() {
    let (root, service) = versioning_fixture("{% block content %}same{% endblock %}", "");
    let path = s(&root.path().join("custom/plugin.html.twig"));
    let document = Arc::new(TextDocument::new(
        swlsp_uriutil::file_uri(&path),
        "{% sw_extends '@Storefront/storefront/page/example.html.twig' %}\n{% block content %}changed{% endblock %}",
        2,
    ));
    let context = bare_fix_context(
        document,
        TWIG_BLOCK_REDUNDANT_OVERRIDE_CODE,
        content_payload(),
    );
    let error = TwigParentDelegationFix {
        versioning: Some(service),
    }
    .build(&Context::background(), &context)
    .unwrap_err();
    assert!(
        error.to_string().contains("no longer duplicates"),
        "{error}"
    );
}

#[test]
fn one_storefront_finding_offers_snippet_and_translation_fixes() {
    let cache = tempfile::tempdir().unwrap();
    let translations = Arc::new(swlsp_translation::Index::new(cache.path(), None).unwrap());
    let snippets = Arc::new(swlsp_snippet::SnippetIndexer::new(cache.path(), None).unwrap());
    let path = s(&cache.path().join("translations/messages.en.yaml"));
    index_file(translations.as_ref(), &path, "hello.world: Hello world\n");
    let inspections = new_translation_inspections(translations, None, Some(snippets));
    let shopware = inspections[0].clone();
    let uri = "file:///project/src/Resources/views/storefront/page.html.twig";
    let fixture = "{{ '{|frontend.snippet.missing:hello.wrold|}'|trans|striptags }}";
    let (document, problems) = check_diagnostics(&Combined(inspections.into()), uri, fixture);
    let problem = &problems[0];
    assert_eq!(
        problem
            .fixes
            .iter()
            .map(|fix| fix.id.as_str())
            .collect::<Vec<_>>(),
        [
            "replace-with-suggestion",
            "create-snippet",
            "add-missing-translation"
        ]
    );
    check_fix(
        shopware.as_ref(),
        uri,
        fixture,
        "replace-with-suggestion",
        "{{ 'hello.world'|trans|striptags }}",
    );
    let ctx = Context::background();
    let snippet = shopware
        .quick_fixes()
        .into_iter()
        .find(|fix| fix.id().as_str() == "create-snippet")
        .unwrap();
    let command = snippet
        .as_command()
        .unwrap()
        .build_command(
            &ctx,
            &fix_context(&document, problem, &problem.fixes[1], None),
        )
        .unwrap()
        .unwrap();
    assert_eq!(command.command, "shopware.createSnippet");
    assert_eq!(
        command.arguments,
        [Value::from("hello.wrold"), Value::from(uri)]
    );
    let mut fix = fix_context(&document, problem, &problem.fixes[2], None);
    assert_eq!(fix.fix_payload.as_ref().unwrap()["file"], path);
    let add = quick_fix_with_id(shopware.as_ref(), "add-missing-translation");
    let rewrite = add.as_rewrite().unwrap();
    assert!(!rewrite.supports_fix_all());
    fix.document = Arc::new(TextDocument::new(uri, "{{ 'hello.world'|trans }}", 2));
    assert!(
        rewrite
            .build(&ctx, &fix)
            .unwrap_err()
            .to_string()
            .contains("stale")
    );
}

#[test]
fn translation_fix_preserves_unsaved_target() {
    let cache = tempfile::tempdir().unwrap();
    let files = tempfile::tempdir().unwrap();
    let index = Arc::new(swlsp_translation::Index::new(cache.path(), None).unwrap());
    let path = s(&files.path().join("translations/messages.en.yaml"));
    std::fs::create_dir_all(Path::new(&path).parent().unwrap()).unwrap();
    let disk = "known: Known\n";
    std::fs::write(&path, disk).unwrap();
    index_file(index.as_ref(), &path, disk);
    let document = Arc::new(TextDocument::new(
        "file:///source.twig",
        "{{ 'missing'|trans }}",
        1,
    ));
    let uri = swlsp_uriutil::file_uri(&path);
    let target = Arc::new(TextDocument::new(&uri, "known: Unsaved\n", 2));
    let mut documents = HashMap::new();
    documents.insert(
        uri,
        DocumentSnapshot {
            document: target,
            version: Some(2),
        },
    );
    let mut context = bare_fix_context(
        document,
        "symfony.translation.key.missing",
        serde_json::to_value(AddTranslationPayload {
            domain: "messages".into(),
            key: "missing".into(),
            file: path.clone(),
        })
        .unwrap(),
    );
    context.documents = Arc::new(StaticDocumentResolver(documents));
    let fix = AddTranslationFix { index };
    let presentation = fix
        .present(&Context::background(), &context)
        .unwrap()
        .expect("available");
    assert_eq!(
        presentation.title,
        "Symfony: Add translation 'missing' to messages.en.yaml"
    );
    let plan = fix.build(&Context::background(), &context).unwrap();
    assert_eq!(plan.documents.len(), 1);
    assert_eq!(plan.documents[0].version, Some(2));
    assert_eq!(
        plan.documents[0].apply().unwrap(),
        "known: Unsaved\n'missing': 'missing'\n"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), disk);
}

#[test]
fn template_inspection_creates_a_validated_file_plan() {
    let root = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let twig = Arc::new(TwigIndexer::new(cache.path().join("twig-index"), None).unwrap());
    let inspection = new_template(&s(root.path()), Some(twig), None);
    let (document, problems) = check_diagnostics(
        inspection.as_ref(),
        &swlsp_uriutil::file_uri(&s(&root.path().join("templates/page.html.twig"))),
        "{% include '{|twig.template.missing:missing/card.html.twig|}' %}\n",
    );
    let problem = &problems[0];
    assert_eq!(problem.fixes.len(), 1);
    assert_eq!(problem.fixes[0].id.as_str(), "create-template");

    let fix = quick_fix_with_id(inspection.as_ref(), "create-template");
    let plan = fix
        .as_rewrite()
        .unwrap()
        .build(
            &Context::background(),
            &fix_context(&document, problem, &problem.fixes[0], None),
        )
        .unwrap();
    assert!(plan.documents.is_empty());
    assert_eq!(plan.creates.len(), 1);
    assert_eq!(
        plan.creates[0].uri,
        swlsp_uriutil::file_uri(&s(&root.path().join("templates/missing/card.html.twig")))
    );
    assert!(
        !root
            .path()
            .join("templates/missing/card.html.twig")
            .exists()
    );
}

#[test]
fn twig_versioning_inspection_reports_outdated_comment() {
    let (root, service) = versioning_fixture("{% block content %}upstream{% endblock %}", "6.7.2");
    let inspection = new_twig_versioning(Some(service));
    let (_, problems) = check_diagnostics(
        inspection.as_ref(),
        &swlsp_uriutil::file_uri(&s(&root.path().join(PLUGIN))),
        "{% sw_extends '@Storefront/storefront/page/example.html.twig' %}\n{|twig.versioning.outdated:{# shopware-block: deadbeef@6.6.0.0 #}|}\n{% block content %}local{% endblock %}",
    );
    let payload: TwigVersioningPayload =
        serde_json::from_value(problems[0].payload.clone().unwrap()).unwrap();
    assert_eq!(
        payload,
        TwigVersioningPayload {
            block_name: "content".into(),
            has_comment: true,
            core_diff: true,
            recorded_version: "6.6.0.0".into(),
            upstream_path: s(&root.path().join(UPSTREAM)),
        }
    );
    let fixes: Vec<&str> = problems[0]
        .fixes
        .iter()
        .map(|bound| bound.id.as_str())
        .collect();
    assert_eq!(fixes, [TWIG_VERSION_COMMENT_FIX_ID, TWIG_BLOCK_DIFF_FIX_ID]);
}

#[test]
fn include_argument_fixes_preserve_expressions_and_spacing() {
    use crate::diagnostics::INCLUDE_FIX;
    let cache = tempfile::tempdir().unwrap();
    let twig = Arc::new(TwigIndexer::new(cache.path(), None).unwrap());
    index_file(
        twig.as_ref(),
        "/project/templates/card.twig",
        "{% types { title: 'string', count?: 'int', active?: 'bool' } %}",
    );
    let inspection = super::new_include(twig, None);
    let uri = "file:///project/templates/page.twig";
    for (before, after) in [
        (
            "😀{% sw_include 'card.twig' with {'{|twig.include.typo:titel|}': item.title} only %}",
            "😀{% sw_include 'card.twig' with {'title': item.title} only %}",
        ),
        (
            "{% include 'card.twig' with { {|twig.include.typo:titel|} } only %}",
            "{% include 'card.twig' with { title: titel } only %}",
        ),
        (
            "{% set title = 'hello' %}{% include {|twig.include.missing:'card.twig'|} only %}",
            "{% set title = 'hello' %}{% include 'card.twig' with {title: title} only %}",
        ),
        (
            "{% set title = 'hello' %}{% include {|twig.include.missing:'card.twig'|} with {\n    count: 2,\n} only %}",
            "{% set title = 'hello' %}{% include 'card.twig' with {\n    title: title,\n    count: 2,\n} only %}",
        ),
        (
            "{% set title = 'hello' %}{{ include({|twig.include.missing:'card.twig'|}, with_context=false) }}",
            "{% set title = 'hello' %}{{ include('card.twig', with_context=false, variables={title: title}) }}",
        ),
        (
            "{% types { title: 'string' } %}{{ include({|twig.include.missing:'card.twig'|}, {}, false) }}",
            "{% types { title: 'string' } %}{{ include('card.twig', {title: title}, false) }}",
        ),
        (
            "{{ include('card.twig', {count: {|twig.include.type:'42'|}}) }}",
            "{{ include('card.twig', {count: 42}) }}",
        ),
        (
            "{% embed 'card.twig' with {active: {|twig.include.type:'false'|}} %}{% endembed %}",
            "{% embed 'card.twig' with {active: false} %}{% endembed %}",
        ),
    ] {
        check_diagnostics(inspection.as_ref(), uri, before);
        let presentation = check_fix(inspection.as_ref(), uri, before, INCLUDE_FIX, after);
        assert_eq!(presentation.resolution, swlsp_lsp::FixResolution::Lazy);
        check_diagnostics(inspection.as_ref(), uri, after);
    }
}

#[test]
fn include_argument_fixes_require_a_current_contract_and_safe_values() {
    use crate::diagnostics::INCLUDE_FIX;
    let cache = tempfile::tempdir().unwrap();
    let twig = Arc::new(TwigIndexer::new(cache.path(), None).unwrap());
    let target = "/project/templates/card.twig";
    let uri = "file:///project/templates/page.twig";
    index_file(
        twig.as_ref(),
        target,
        "{% types { title: 'string', count?: 'int' } %}",
    );
    let inspection = super::new_include(twig.clone(), None);
    let (_, problems) = check_diagnostics(
        inspection.as_ref(),
        uri,
        r"
{% set title = 42 %}
{% include {|twig.include.missing:'card.twig'|} with {count: {|twig.include.type:'001'|}} only %}",
    );
    assert!(problems.iter().all(|problem| problem.fixes.is_empty()));
    let (doc, problems) = check_diagnostics(
        inspection.as_ref(),
        uri,
        "{% include 'card.twig' with { {|twig.include.typo:titel|}: 'hello' } only %}",
    );
    let fix = quick_fix_with_id(inspection.as_ref(), INCLUDE_FIX);
    let rewrite = fix.as_rewrite().unwrap();
    assert!(!rewrite.supports_fix_all());
    let context = fix_context(&doc, &problems[0], &problems[0].fixes[0], None);
    let live = swlsp_parser_twig::parse("{% types { titel: 'string' } %}");
    twig.set_open_template(target, Some(&live.tree));
    let error = rewrite.build(&Context::background(), &context).unwrap_err();
    assert!(error.to_string().contains("declaration changed"));
    twig.set_open_template(target, None);
    rewrite.build(&Context::background(), &context).unwrap();
}

#[test]
fn component_prop_fixes_preserve_bindings_quotes_and_reject_stale_declarations() {
    use crate::diagnostics::PROP_FIX;
    use swlsp_twigcomponent::Index;
    let cache = tempfile::tempdir().unwrap();
    let twig = Arc::new(TwigIndexer::new(cache.path(), None).unwrap());
    let components = Arc::new(Index::new(cache.path(), None).unwrap());
    crate::set_component_test_deps(&components, None, Some(twig.clone()));
    let target = "/project/templates/components/Alert.html.twig";
    let source = "{# @prop count int #}\n{# @prop active bool #}\n{% props label, count = 0, active = false %}";
    index_file(twig.as_ref(), target, source);
    index_file(components.as_ref(), target, source);
    let inspection = super::new_component_props(components.clone(), twig, None);
    let uri = "file:///project/templates/page.html.twig";
    for (before, after) in [
        (
            r#"😀<twig:Alert :{|twig.component.prop.typo:lable|}="item.title" />"#,
            r#"😀<twig:Alert :label="item.title" />"#,
        ),
        (
            "{{ component('Alert', {'{|twig.component.prop.typo:lable|}': value}) }}",
            "{{ component('Alert', {'label': value}) }}",
        ),
        (
            "{{ component('Alert', { {|twig.component.prop.typo:lable|} }) }}",
            "{{ component('Alert', { label: lable }) }}",
        ),
        (
            r#"<twig:Alert label="x" active={|twig.component.prop.type:"false"|} />"#,
            r#"<twig:Alert label="x" :active="false" />"#,
        ),
        (
            "{% component 'Alert' with {label: item, count: {|twig.component.prop.type:'42'|} } %}{% endcomponent %}",
            "{% component 'Alert' with {label: item, count: 42 } %}{% endcomponent %}",
        ),
        (
            "{% set label = 'a' %}<twig:{|twig.component.prop.missing:Alert|} />",
            r#"{% set label = 'a' %}<twig:Alert :label="label" />"#,
        ),
        (
            "{% set label = 'a' %}{% component '{|twig.component.prop.missing:Alert|}' only %}{% endcomponent %}",
            "{% set label = 'a' %}{% component 'Alert' with {label: label} only %}{% endcomponent %}",
        ),
        (
            "{% set label = 'a' %}{{ component('{|twig.component.prop.missing:Alert|}') }}",
            "{% set label = 'a' %}{{ component('Alert', {label: label}) }}",
        ),
        (
            "{% set label = 'a' %}{{ component(name: '{|twig.component.prop.missing:Alert|}') }}",
            "{% set label = 'a' %}{{ component(name: 'Alert', props: {label: label}) }}",
        ),
        (
            "{% set label = 'a' %}{{ component('{|twig.component.prop.missing:Alert|}', {\n  count: 1,\n}) }}",
            "{% set label = 'a' %}{{ component('Alert', {\n  label: label,\n  count: 1,\n}) }}",
        ),
    ] {
        let presentation = check_fix(inspection.as_ref(), uri, before, PROP_FIX, after);
        assert!(!presentation.title.is_empty());
    }
    let (doc, problems) = check_diagnostics(
        inspection.as_ref(),
        uri,
        "<twig:Alert {|twig.component.prop.typo:lable|}=\"value\" />",
    );
    let fix = quick_fix_with_id(inspection.as_ref(), PROP_FIX);
    let rewrite = fix.as_rewrite().unwrap();
    assert!(!rewrite.supports_fix_all());
    let context = fix_context(&doc, &problems[0], &problems[0].fixes[0], None);
    index_file(components.as_ref(), target, "{% props lable %}");
    assert!(
        rewrite
            .build(&Context::background(), &context)
            .unwrap_err()
            .to_string()
            .contains("declaration changed")
    );
}
