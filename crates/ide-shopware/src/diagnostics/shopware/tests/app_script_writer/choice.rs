use super::*;
use crate::inspections::CHANGE_WRITER_CHOICE;

pub(in super::super) fn index(dal: &swlsp_shopware_dal::Index, php: &swlsp_php::PhpIndex) {
    let source = ParsedFile::from_source(
        "/project/Listing.php",
        r"<?php
namespace App;
enum State: string { case Live = 'live'; case Draft = 'draft'; case Archive = 'archived'; }
enum Code: int { case Free = 0; case Paid = 10; }
enum Partial: string { case Pending = 'pending'; case Other = Foo::BAR; }
class ListingDefinition extends EntityDefinition {
    public const ENTITY_NAME = 'listing';
    public const GROSS = 'gross';
    protected function defineFields() { return new FieldCollection([
        new EnumField('state','state',State::Draft),
        new EnumField('code','code',Code::Free),
        new EnumField('uncertain','uncertain',Partial::Pending),
        new EnumField('missing','missing',Unknown::Foo),
        (new EnumField('limited','limited',State::Live))->addFlags(new Choice(['live', 'draft'], true)),
        (new StringField('basis','basis'))->addFlags(new Choice([self::GROSS,'net'], strict:true)),
        (new StringField('tie','tie'))->addFlags(new Choice(['cat','hat'], true)),
        (new StringField('hint','hint'))->addFlags(new Choice(['news'])),
        (new StringField('partial','partial'))->addFlags(new Choice(['news',getChoice()], true)),
        (new StringField('unresolved','unresolved'))->addFlags(new Choice(['available',Foo::BAR], true)),
        (new IntField('level','level'))->addFlags(new Choice([10,20], true)),
        (new FloatField('size','size'))->addFlags(new Choice([1,1.5,'3'], true)),
        new OneToManyAssociationField('children',self::class,'parent_id'),
    ]); }
}",
    );
    dal.index(&source).unwrap();
    php.index(&source).unwrap();
}

#[test]
fn checks_backing_values_and_only_enforced_choices() {
    with_inspection(|inspection| {
        let (_, problems) = check_diagnostics(
            inspection,
            URI,
            r#"
{% do services.writer.upsert('listing', [
    {state: 'draft', code: 0, basis: 'gross', level: 20, size: '1.50'},
    {state: 'live', code: +10, basis: 'net', level: 10, size: 3.0},
    {state: {|app_script.invalid-writer-choice:'Draft'|}, code: {|app_script.invalid-writer-choice:'10'|}},
    {basis: {|app_script.invalid-writer-choice:'gorss'|}, level: {|app_script.invalid-writer-choice:15|}, size: {|app_script.invalid-writer-choice:'2.5'|}},
    {state: {|app_script.invalid-writer-choice:10|}, limited: {|app_script.invalid-writer-choice:'archived'|}},
    {level: {|app_script.invalid-writer-value:'15'|}, basis: {|app_script.invalid-writer-value:false|}},
    {state: null, basis: null, level: null, code: hook.value, size: 1},
    {state: 'live' ~ suffix, basis: state|lower, hint: 'future'},
    {partial: 'future', uncertain: 'future', unresolved: 'future', missing: 'future'},
    {state: 'draft'|upper, code: null, basis: 'n\et'},
    {state: 'invalid', state:'draft'}, {(key): foo, code: 42}
]) %}
"#,
        );
        assert_eq!(
            problems[0].message,
            "Field 'listing.state' expects one of 'archived', 'draft', 'live'."
        );
        assert_eq!(problems[0].fixes.len(), 1);
        assert_eq!(problems[2].fixes.len(), 1);
        assert!(problems[3..].iter().all(|p| p.fixes.is_empty()));
    });
}

#[test]
fn follows_aliases_and_ignores_ambiguous_or_distant_corrections() {
    with_inspection(|inspection| {
        let (_, problems) = check_diagnostics(
            inspection,
            URI,
            r#"
{% set shared = 'dratf' %}
{% set row = {state: {|app_script.invalid-writer-choice:shared|}, tie: {|app_script.invalid-writer-choice:'bat'|}} %}
{% set rows = [row, {children: [{basis: {|app_script.invalid-writer-choice:'other'|}}]}] %}
{% do services.writer.sync({save: {action:'upsert', entity:'listing', payload:rows}}) %}
{% do services.writer.upsert('listing', rows) %}
"#,
        );
        assert!(problems.iter().all(|p| p.fixes.is_empty()));
    });
}

#[test]
fn spelling_fix_preserves_quotes_and_rejects_stale_documents() {
    with_inspection(|inspection| {
        for (field, raw, correct) in [
            ("basis", "'gorss'", "'gross'"),
            ("state", "\"dratf\"", "\"draft\""),
            ("state", "'LIVE'", "'live'"),
        ] {
            let row = |text: &str| {
                format!(
                    "🔎 {{% set row = {{{field}: ({text})}} %}}{{% do services.writer.upsert('listing',[row]) %}}"
                )
            };
            let source = row(&format!("{{|app_script.invalid-writer-choice:{raw}|}}"));
            let after = row(correct);
            let presentation = check_fix(inspection, URI, &source, CHANGE_WRITER_CHOICE, &after);
            assert_eq!(presentation.title, format!("Use {correct}"));
            assert!(!presentation.preferred);
            check_diagnostics(inspection, URI, &after);
            let (doc, problems) = check_diagnostics(inspection, URI, &source);
            let issue = &problems[0];
            let mut fix = fix_context(&doc, issue, &issue.fixes[0], None);
            fix.document = Arc::new(TextDocument::new(URI, &after, 2));
            let action = quick_fix_with_id(inspection, CHANGE_WRITER_CHOICE);
            let rewrite = action.as_rewrite().unwrap();
            assert!(!rewrite.supports_fix_all());
            assert!(rewrite.build(&Context::background(), &fix).is_err());
        }
    });
}
