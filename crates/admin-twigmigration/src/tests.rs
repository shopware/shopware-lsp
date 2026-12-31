//! Migration compilation tests and a dry run against a real Shopware checkout.

use std::collections::HashSet;

use swlsp_parser_twig::query as twigquery;
use swlsp_parser_twig::syntax::{HTML_STARTING_TAG, HTML_TAG};

use swlsp_syntax::SyntaxNode;

use super::*;

fn compile_source(source: &str, rule: &Rule) -> String {
    let parse = swlsp_parser_twig::parse(source);
    assert!(parse.errors.is_empty(), "{:?}", parse.errors);
    for tag in twigquery::nodes(&parse.root(), &[HTML_TAG]) {
        let starts = twigquery::nodes(&tag, &[HTML_STARTING_TAG]);
        if starts
            .first()
            .and_then(twigquery::html_tag_name)
            .is_some_and(|name| name == rule.source_tag)
        {
            let edits = compile(
                source,
                &tag,
                rule,
                "acme-card.html.twig",
                CheckboxModel::Checked,
            )
            .expect("compile");
            return swlsp_rewrite::apply(source, &edits).expect("apply");
        }
    }
    panic!("source tag not found: {}", rule.source_tag);
}

#[test]
fn compile_administration_twig_migrations() {
    let tests = [
        (
            "empty state",
            "empty-state",
            r#"<sw-empty-state title="a" subline="b" icon="c" />"#,
            r#"<mt-empty-state headline="a" description="b" icon="c" centered />"#,
        ),
        (
            "radio field",
            "radio-field",
            r#"<sw-radio-field :options="a" />"#,
            r#"<mt-radio-group-root>
    <mt-radio-group-list>
        <mt-radio-group-item
            v-for="(option, index) in a"
            :id="`acme-card-radio-1-${index}`"
            :key="index"
            :value="option.value"
            :label="option.name"
            :disabled="option.disabled"
        />
    </mt-radio-group-list>
</mt-radio-group-root>"#,
        ),
        (
            "alert variant",
            "alert",
            r#"<sw-alert variant="error">Failure</sw-alert>"#,
            r#"<mt-banner variant="critical">Failure</mt-banner>"#,
        ),
        (
            "button route and variant",
            "button",
            r#"<sw-button variant="ghost-danger" :router-link="detailRoute">Open</sw-button>"#,
            r#"<mt-button variant="critical" @click="$router.push(detailRoute)" ghost>Open</mt-button>"#,
        ),
        (
            "button ghost",
            "button",
            r#"<sw-button variant="ghost">Open</sw-button>"#,
            r#"<mt-button variant="primary" ghost>Open</mt-button>"#,
        ),
        (
            "card",
            "card",
            r#"<sw-card>Content</sw-card>"#,
            r#"<mt-card>Content</mt-card>"#,
        ),
        (
            "checkbox",
            "checkbox-field",
            r#"<sw-checkbox-field v-model:value="enabled"><template #label>Enabled</template></sw-checkbox-field>"#,
            r#"<mt-checkbox v-model:checked="enabled" label="Enabled"></mt-checkbox>"#,
        ),
        (
            "colorpicker",
            "colorpicker",
            r#"<sw-colorpicker :value="color"><template #label>{{ $t('color') }}</template></sw-colorpicker>"#,
            r#"<mt-colorpicker :model-value="color" :label="$t('color')"></mt-colorpicker>"#,
        ),
        (
            "datepicker",
            "datepicker",
            r#"<sw-datepicker v-model:value="date" />"#,
            r#"<mt-datepicker v-model="date" />"#,
        ),
        (
            "email",
            "email-field",
            r#"<sw-email-field value="a@example.com" size="medium" />"#,
            r#"<mt-email-field model-value="a@example.com" size="default" />"#,
        ),
        (
            "icon",
            "icon",
            r#"<sw-icon name="regular-times-s" small />"#,
            r#"<mt-icon name="regular-times-s" size="16px" />"#,
        ),
        ("loader", "loader", r#"<sw-loader />"#, r#"<mt-loader />"#),
        (
            "number",
            "number-field",
            r#"<sw-number-field :value="amount" @update:value="changed" />"#,
            r#"<mt-number-field :model-value="amount" @update:model-value="changed" />"#,
        ),
        (
            "password slots",
            "password-field",
            r#"<sw-password-field><template #label>Password</template><template #hint>{{ hint }}</template></sw-password-field>"#,
            r#"<mt-password-field label="Password" :hint="hint"></mt-password-field>"#,
        ),
        (
            "progress",
            "progress-bar",
            r#"<sw-progress-bar value="5" />"#,
            r#"<mt-progress-bar model-value="5" />"#,
        ),
        (
            "select prop",
            "select-field",
            r#"<sw-select-field :value="selected" :options="options" />"#,
            r#"<mt-select :model-value="selected" :options="options" />"#,
        ),
        (
            "select option children",
            "select-field",
            r#"<sw-select-field><option value="one">One</option><option :value="other">{{ otherLabel }}</option></sw-select-field>"#,
            r#"<mt-select :options="[{ label: 'One', value: 'one' }, { label: otherLabel, value: other }]"></mt-select>"#,
        ),
        (
            "skeleton",
            "skeleton-bar",
            r#"<sw-skeleton-bar />"#,
            r#"<mt-skeleton-bar />"#,
        ),
        (
            "switch uses Meteor model API",
            "switch-field",
            r#"<sw-switch-field value="true" @update:value="changed" />"#,
            r#"<mt-switch model-value="true" @update:model-value="changed" />"#,
        ),
        (
            "text uses one-way model value",
            "text-field",
            r#"<sw-text-field :value="computedName" :required="true" />"#,
            r#"<mt-text-field :model-value="computedName" required />"#,
        ),
        (
            "textarea event",
            "textarea-field",
            r#"<sw-textarea-field v-model:value="description" @update:value="changed" />"#,
            r#"<mt-textarea v-model="description" @update:model-value="changed" />"#,
        ),
        (
            "url",
            "url-field",
            r#"<sw-url-field :value="url"><template #label>URL</template></sw-url-field>"#,
            r#"<mt-url-field :model-value="url" label="URL"></mt-url-field>"#,
        ),
        (
            "popover preserves structural condition",
            "popover",
            r#"<sw-popover v-if="open" :resizeWidth="true">Content</sw-popover>"#,
            r#"<mt-floating-ui v-if="open" :match-reference-width="true" :is-opened="true">Content</mt-floating-ui>"#,
        ),
    ];
    let mut covered = HashSet::new();
    for (name, rule_id, before, expected) in tests {
        let rule = rule_by_id(rule_id).expect(name);
        let updated = compile_source(before, rule);
        assert_eq!(updated, expected, "{name}");
        assert!(
            swlsp_parser_twig::parse(&updated).errors.is_empty(),
            "{name}"
        );
        covered.insert(rule_id);
    }
    for rule in rules() {
        assert!(covered.contains(rule.id), "missing fixture for {}", rule.id);
    }
}

#[test]
fn compile_rejects_lossy_upstream_fixes() {
    let tests = [
        ("card", "<sw-card aiBadge>Content</sw-card>"),
        (
            "card",
            r#"<sw-card :contentPadding="hasPadding">Content</sw-card>"#,
        ),
        (
            "checkbox-field",
            "<sw-checkbox-field><template #hint>Do not lose me</template></sw-checkbox-field>",
        ),
        (
            "email-field",
            r#"<sw-email-field @base-field-mounted="mounted" />"#,
        ),
        ("select-field", r#"<sw-select-field :aside="aside" />"#),
        ("button", r#"<sw-button :variant="variant" />"#),
        ("popover", r#"<sw-popover :zIndex="level" />"#),
    ];
    for (rule_id, source) in tests {
        let rule = rule_by_id(rule_id).expect(rule_id);
        let parse = swlsp_parser_twig::parse(source);
        assert!(parse.errors.is_empty());
        let tags = twigquery::nodes(&parse.root(), &[HTML_TAG]);
        assert!(!tags.is_empty());
        let error = compile(
            source,
            &tags[0],
            rule,
            "acme-card.html.twig",
            CheckboxModel::Checked,
        )
        .expect_err(source);
        assert!(error.is_unsafe(), "{source}: {error}");
    }
}

/// The messages for the one element of `source`, and the element after all
/// of their edits.
fn leftovers_of(source: &str, declared: &[Api<'_>]) -> (Vec<String>, String) {
    leftovers_with(source, declared, CheckboxModel::Checked)
}

fn leftovers_with(
    source: &str,
    declared: &[Api<'_>],
    checkbox: CheckboxModel,
) -> (Vec<String>, String) {
    let mut result = source.to_owned();
    let mut messages: Vec<String> = Vec::new();
    loop {
        let root = swlsp_parser_twig::parse(&result).root();
        let tag = twigquery::nodes(&root, &[HTML_TAG]).remove(0);
        let found = leftovers(&result, &tag, checkbox, &|api| declared.contains(&api));
        if messages.is_empty() {
            messages = found
                .iter()
                .map(|leftover| leftover.message.clone())
                .collect();
        }
        let Some(edits) = found.into_iter().find_map(|leftover| leftover.edits) else {
            return (messages, result);
        };
        result = swlsp_rewrite::apply(&result, &edits).expect("apply");
    }
}

#[test]
fn leftovers_of_the_old_components() {
    use Api::{Prop, Slot};
    let value = &[Prop("modelValue"), Prop("label")][..];
    for (source, declared, messages, expected) in [
        (
            r#"<mt-text-field :value="a" @update:value="b" is-invalid><template #label>{{ $t('c') }}</template></mt-text-field>"#,
            value,
            &[
                "mt-text-field has no prop 'value'; use 'model-value'",
                "mt-text-field does not emit 'update:value'; use 'update:model-value'",
                "mt-text-field has no prop 'isInvalid'; pass an 'error' object",
                "mt-text-field has no slot 'label'; use the prop 'label'",
            ][..],
            r#"<mt-text-field :model-value="a" @update:model-value="b" is-invalid :label="$t('c')"></mt-text-field>"#,
        ),
        (
            r#"<mt-select v-model:value="a"><option value="b">c</option></mt-select>"#,
            value,
            &[
                "mt-select has no prop 'value'; use 'v-model' for 'model-value'",
                "mt-select does not render <option>; use the prop 'options'",
            ],
            r#"<mt-select v-model="a" :options="[{ label: 'c', value: 'b' }]"></mt-select>"#,
        ),
        (
            r#"<mt-checkbox v-bind:value="a" partlyChecked padded><template #hint>b</template></mt-checkbox>"#,
            &[Prop("checked"), Prop("partial")],
            &[
                "mt-checkbox has no prop 'value'; use 'checked'",
                "mt-checkbox has no prop 'partlyChecked'; use 'partial'",
                "mt-checkbox has no prop 'padded'",
                "mt-checkbox has no slot 'hint'; use the prop 'help-text'",
            ],
            r#"<mt-checkbox :checked="a" partial><template #hint>b</template></mt-checkbox>"#,
        ),
        (
            r#"<mt-banner appearance="default" :showIcon="a || b"><template #actions>c</template></mt-banner>"#,
            &[Prop("hideIcon")],
            &[
                "mt-banner has no prop 'appearance'",
                "mt-banner has no prop 'showIcon'; use 'hide-icon' for the opposite",
                "mt-banner has no slot 'actions'; put the actions into its content",
            ],
            r#"<mt-banner :hide-icon="!(a || b)"><template #actions>c</template></mt-banner>"#,
        ),
        (
            r#"<mt-banner :show-icon="false" />"#,
            &[],
            &["mt-banner has no prop 'showIcon'; use 'hide-icon' for the opposite"],
            r#"<mt-banner hide-icon />"#,
        ),
        (
            r#"<mt-icon name="a" small />"#,
            &[],
            &["mt-icon has no prop 'small'; use size=\"16px\""],
            r#"<mt-icon name="a" size="16px" />"#,
        ),
        (
            r#"<mt-icon name="a" :large="b" />"#,
            &[],
            &["mt-icon has no prop 'large'; use size=\"32px\""],
            r#"<mt-icon name="a" :large="b" />"#,
        ),
        (
            r#"<mt-button variant="danger" :router-link="{ name: 'a' }" />"#,
            &[],
            &["mt-button has no prop 'routerLink'; use @click with $router.push()"],
            r#"<mt-button variant="danger" @click="$router.push({ name: 'a' })" />"#,
        ),
        (
            r#"<mt-button :routerLink="{ name: 'a' }" />"#,
            &[],
            &["mt-button has no prop 'routerLink'; use @click with $router.push()"],
            r#"<mt-button @click="$router.push({ name: 'a' })" />"#,
        ),
        // The old name goes when the new one says the same.
        (
            r#"<mt-text-field v-model:value="a" v-model="a" label="b" />"#,
            value,
            &["mt-text-field has no prop 'value'; use 'v-model' for 'model-value'"],
            r#"<mt-text-field v-model="a" label="b" />"#,
        ),
        // Different values at once need a decision.
        (
            r#"<mt-url-field :value="a" :model-value="b" />"#,
            value,
            &["mt-url-field has no prop 'value'; use 'model-value'"],
            r#"<mt-url-field :value="a" :model-value="b" />"#,
        ),
        // The component of the project has the last word.
        (
            r#"<mt-text-field :value="a" @update:value="b" />"#,
            &[],
            &[],
            r#"<mt-text-field :value="a" @update:value="b" />"#,
        ),
        (
            r#"<mt-checkbox padded><template #hint>a</template></mt-checkbox>"#,
            &[Prop("padded"), Slot("hint")],
            &[],
            r#"<mt-checkbox padded><template #hint>a</template></mt-checkbox>"#,
        ),
        (
            r#"<mt-text-field id="a" v-if="b" label="c" /><acme-field value="d" />"#,
            value,
            &[],
            r#"<mt-text-field id="a" v-if="b" label="c" /><acme-field value="d" />"#,
        ),
    ] {
        let (found, result) = leftovers_of(source, declared);
        assert_eq!(found, messages, "{source}");
        assert_eq!(result, expected);
    }
}

#[test]
fn empty_state_passes_the_module_fallbacks() {
    let rule = rule_by_id("empty-state").expect("rule");
    for (source, expected) in [
        (
            r#"<sw-empty-state v-else :title="$tc('a')" :absolute="false" color="red" auto-height />"#,
            r#"<mt-empty-state v-else :headline="$tc('a')" :description="$t($route.meta.$module.description)" :icon="$route.meta.$module.icon" centered />"#,
        ),
        (
            r#"<sw-empty-state title="a" subline="b" icon="regular-box" />"#,
            r#"<mt-empty-state headline="a" description="b" icon="regular-box" centered />"#,
        ),
        // The old component replaces null and undefined, too.
        (
            r#"<sw-empty-state :title="a" :subline="$t('b')" :icon="entity.icon" />"#,
            r#"<mt-empty-state :headline="a" :description="$t('b')" :icon="entity.icon ?? $route.meta.$module.icon" centered />"#,
        ),
        (
            r#"<sw-empty-state title="a" :subline="b || c" icon="d" centered />"#,
            r#"<mt-empty-state headline="a" :description="(b || c) ?? $t($route.meta.$module.description)" icon="d" centered />"#,
        ),
        (
            r#"<sw-empty-state title="a" :subline="b ? $t('c') : 'd'" :icon="$route.meta.$module.icon" />"#,
            r#"<mt-empty-state headline="a" :description="b ? $t('c') : 'd'" :icon="$route.meta.$module.icon" centered />"#,
        ),
        (
            r#"<sw-empty-state title="a" subline="b" icon="c" :show-description="false" />"#,
            r#"<mt-empty-state headline="a" description="" icon="c" centered />"#,
        ),
        (
            r#"<sw-empty-state title="a" subline="it's" icon="c" :showDescription="total > 1" />"#,
            r#"<mt-empty-state headline="a" :description="(total > 1) ? 'it\'s' : ''" icon="c" centered />"#,
        ),
        (
            r#"<sw-empty-state title="a" icon="c"><p> No {# note #}
            </p></sw-empty-state>"#,
            "",
        ),
        (
            r#"<sw-empty-state title="a" icon="c"><p> No
                orders </p></sw-empty-state>"#,
            r#"<mt-empty-state headline="a" icon="c" description="No orders" centered></mt-empty-state>"#,
        ),
        (
            r#"<sw-empty-state title="a" icon="b" subline="c"><template #icon><mt-icon :name="icon" size="60px" /></template><template #default>{{ "d" + e }}</template><template v-if="f" #actions><mt-button /></template></sw-empty-state>"#,
            r#"<mt-empty-state headline="a" :icon="icon" :description="&quot;d&quot; + e" centered><template v-if="f" #button><mt-button /></template></mt-empty-state>"#,
        ),
        (
            r#"<sw-empty-state title="a"><template #icon><img src="b"></template></sw-empty-state>"#,
            "",
        ),
        (
            r#"<sw-empty-state title="a"><template v-if="b" #icon><mt-icon name="c" /></template></sw-empty-state>"#,
            "",
        ),
        (
            r#"<sw-empty-state title="a"><i18n-t tag="p" keypath="b" /></sw-empty-state>"#,
            "",
        ),
        (
            r#"<sw-empty-state title="a"><template #[slot]>b</template></sw-empty-state>"#,
            "",
        ),
        (
            r#"<sw-empty-state title="a">{% block b %}<template #actions></template>{% endblock %}</sw-empty-state>"#,
            "",
        ),
        (r#"<sw-empty-state title="a" subline="<b>b</b>" />"#, ""),
        (r#"<sw-empty-state v-bind="props" />"#, ""),
    ] {
        check_migration(source, rule, expected);
    }
}

/// An empty `expected` stands for a refused migration.
fn check_migration(source: &str, rule: &Rule, expected: &str) {
    let root = swlsp_parser_twig::parse(source).root();
    let tag = twigquery::nodes(&root, &[HTML_TAG])
        .into_iter()
        .find(|tag| {
            HtmlTag::cast(tag.clone())
                .and_then(|tag| tag.name())
                .is_some_and(|name| name.text() == rule.source_tag)
        })
        .expect(source);
    match compile(
        source,
        &tag,
        rule,
        "file:///acme/acme-card.html.twig",
        CheckboxModel::Checked,
    ) {
        Ok(edits) => {
            let result = swlsp_rewrite::apply(source, &edits).expect(source);
            assert_eq!(result, expected, "{source}");
            assert!(swlsp_parser_twig::parse(&result).errors.is_empty());
        }
        Err(error) => {
            assert!(error.is_unsafe(), "{source}: {error}");
            assert_eq!(expected, "", "{source}: {error}");
        }
    }
}

#[test]
fn radio_field_gets_an_item_for_each_option() {
    let rule = rule_by_id("radio-field").expect("rule");
    check_migration(
        r#"<div>
    <sw-radio-field
        v-model:value="mode"
        class="acme"
        bordered
        :description="$t('a')"
        :options="modes"
        @update:value="save" />
</div>"#,
        rule,
        r#"<div>
    <mt-radio-group-root
        v-model="mode"
        class="acme"
        :hint="$t('a')"
        @update:model-value="save"
    >
        <mt-radio-group-list>
            <mt-radio-group-item
                v-for="(option, index) in modes"
                :id="`acme-card-radio-1-${index}`"
                :key="index"
                :value="option.value"
                :label="option.name"
                :disabled="option.disabled"
            />
        </mt-radio-group-list>
    </mt-radio-group-root>
</div>"#,
    );
    check_migration(
        r#"<mt-radio-group-root /><sw-radio-field :value="mode" block :options='[{ value: "a" }]'></sw-radio-field>"#,
        rule,
        r#"<mt-radio-group-root /><mt-radio-group-root :model-value="mode">
    <mt-radio-group-list>
        <mt-radio-group-card-item
            v-for='(option, index) in [{ value: "a" }]'
            :id="`acme-card-radio-2-${index}`"
            :key="index"
            :value="option.value"
            :label="option.name"
            :disabled="option.disabled"
            :description="option.description"
        />
    </mt-radio-group-list>
</mt-radio-group-root>"#,
    );
    for source in [
        r#"<sw-radio-field v-model:value="a" />"#,
        r#"<sw-radio-field v-model:value="a" :options="b" v-bind="$attrs" />"#,
        r#"<sw-radio-field v-model:value="a" :options="b" :block="c" />"#,
        r#"<sw-radio-field :value="a" :options="b" :is-inherited="c" />"#,
        r#"<sw-radio-field :value="a" :options="b" @inheritance-remove="c" />"#,
        r#"<sw-radio-field :value="a" :options="b"><template #label>c</template></sw-radio-field>"#,
        r#"<div v-for="a in b"><sw-radio-field :value="a" :options="b" /></div>"#,
        r##"<a><template #a="{ c }"><sw-radio-field :value="c" :options="b" /></template></a>"##,
    ] {
        check_migration(source, rule, "");
    }
}

#[test]
fn rules_exclude_unavailable_external_link_migration() {
    assert!(rule_by_id("external-link").is_none());
    assert!(rule_for_tag("sw-external-link").is_none());
}

#[test]
fn err_unsafe_is_stable() {
    let error = unsafe_("reason");
    assert!(error.is_unsafe());
    assert_eq!(
        error.to_string(),
        "administration Twig migration is not safely automatable: reason"
    );
}

fn real_world_root() -> std::path::PathBuf {
    std::env::var_os("SHOPWARE_LSP_REAL_WORLD_ROOT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
                .join("Developer/sw-trunk")
        })
}

fn administration_templates(root: &std::path::Path) -> Vec<std::path::PathBuf> {
    fn walk(directory: &std::path::Path, result: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(directory) else {
            return;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if matches!(
                    entry.file_name().to_str(),
                    Some(".git" | "node_modules" | "vendor")
                ) {
                    continue;
                }
                walk(&path, result);
            } else if path.extension().is_some_and(|ext| ext == "twig")
                && path
                    .to_string_lossy()
                    .contains("/Resources/app/administration/")
            {
                result.push(path);
            }
        }
    }
    let mut result = Vec::new();
    walk(root, &mut result);
    result
}

fn count_tag(root: &SyntaxNode, name: &str) -> usize {
    twigquery::nodes(root, &[HTML_STARTING_TAG])
        .iter()
        .filter(|start| twigquery::html_tag_name(start).is_some_and(|tag| tag == name))
        .count()
}

/// Dry-runs every currently applicable fix against a real checkout; never
/// writes to it.
#[test]
#[ignore = "needs a real-world Shopware checkout"]
fn administration_twig_migrations_on_trunk() {
    let root = real_world_root();
    if !root.is_dir() {
        eprintln!(
            "real-world Shopware checkout is unavailable: {}",
            root.display()
        );
        return;
    }
    // (reported, fixed, manual) per rule id.
    let mut counts: std::collections::HashMap<&str, (usize, usize, usize)> =
        std::collections::HashMap::new();
    for path in administration_templates(&root) {
        let Ok(content) = std::fs::read(&path) else {
            continue;
        };
        let source = String::from_utf8_lossy(&content).into_owned();
        let parsed = swlsp_parser_twig::parse(&source);
        let parsed_root = parsed.root();
        for node in twigquery::nodes(&parsed_root, &[HTML_TAG]) {
            let Some(name) = twigquery::nodes(&node, &[HTML_STARTING_TAG])
                .first()
                .and_then(twigquery::html_tag_name)
            else {
                continue;
            };
            let Some(rule) = rule_for_tag(&name) else {
                continue;
            };
            let total = counts.entry(rule.id).or_default();
            total.0 += 1;
            let edits = match compile(
                &source,
                &node,
                rule,
                "acme-card.html.twig",
                CheckboxModel::Checked,
            ) {
                Ok(edits) => edits,
                Err(error) if error.is_unsafe() => {
                    total.2 += 1;
                    continue;
                }
                Err(error) => panic!("{} in {}: {error}", rule.id, path.display()),
            };
            let updated = swlsp_rewrite::apply(&source, &edits)
                .unwrap_or_else(|error| panic!("{} in {}: {error}", rule.id, path.display()));
            let updated_parse = swlsp_parser_twig::parse(&updated);
            assert!(
                updated_parse.errors.len() <= parsed.errors.len(),
                "{} introduced a Twig parse error in {}",
                rule.id,
                path.display()
            );
            assert!(
                count_tag(&updated_parse.root(), rule.source_tag)
                    < count_tag(&parsed_root, rule.source_tag),
                "{} did not remove its source tag in {}",
                rule.id,
                path.display()
            );
            total.1 += 1;
        }
    }
    let mut all = (0, 0, 0);
    for rule in rules() {
        let total = counts.get(rule.id).copied().unwrap_or_default();
        all.0 += total.0;
        all.1 += total.1;
        all.2 += total.2;
        if total.0 != 0 {
            eprintln!(
                "{}: reported={} fixed={} manual={}",
                rule.id, total.0, total.1, total.2
            );
        }
    }
    assert!(
        all.0 > 0,
        "trunk should contain at least one legacy Administration component"
    );
    assert_eq!(all.0, all.1 + all.2);
    eprintln!("total: reported={} fixed={} manual={}", all.0, all.1, all.2);
}

#[test]
fn migration_keeps_the_link_of_a_button() {
    let rule = rule_by_id("button").expect("rule");
    for (before, after) in [
        (
            r#":routerLink="{ name: 'a' }""#,
            "$router.push({ name: 'a' })",
        ),
        (r#"v-bind:routerLink="a""#, "$router.push(a)"),
        (r#"routerLink="a.b""#, "$router.push('a.b')"),
    ] {
        assert_eq!(
            compile_source(&format!("<sw-button {before}>b</sw-button>"), rule),
            format!(r#"<mt-button @click="{after}">b</mt-button>"#)
        );
    }
}

/// Templates for Shopware 6.6 and 6.7 bind both names.
#[test]
fn migration_merges_equal_bindings() {
    let rule = rule_by_id("text-field").expect("rule");
    for (before, after) in [
        (
            r#"<sw-text-field v-model:value="a" v-model="a" label="b" />"#,
            r#"<mt-text-field v-model="a" label="b" />"#,
        ),
        (
            "<sw-text-field\n    v-model=\"a\"\n    v-model:value=\"a\"\n    label=\"b\"\n/>",
            "<mt-text-field\n    v-model=\"a\"\n    label=\"b\"\n/>",
        ),
        (
            r#"<sw-text-field :value="a" v-bind:modelValue="a" @update:value="b" @update:modelValue="b" />"#,
            r#"<mt-text-field v-bind:modelValue="a" @update:modelValue="b" />"#,
        ),
    ] {
        assert_eq!(compile_source(before, rule), after);
    }
    for source in [
        r#"<sw-text-field v-model:value="a" v-model="b" />"#,
        r#"<sw-text-field v-model:value="a" v-model.trim="a" />"#,
    ] {
        let tag = twigquery::nodes(&swlsp_parser_twig::parse(source).root(), &[HTML_TAG]).remove(0);
        let error = compile(source, &tag, rule, "a.html.twig", CheckboxModel::Checked);
        assert!(error.expect_err(source).is_unsafe(), "{source}");
    }
}

#[test]
fn checkbox_uses_v_model_where_every_release_has_it() {
    let rule = rule_by_id("checkbox-field").expect("rule");
    let source =
        r#"<sw-checkbox-field v-model:value="a" v-model="a" @update:value="b" partlyChecked />"#;
    let tag = twigquery::nodes(&swlsp_parser_twig::parse(source).root(), &[HTML_TAG]).remove(0);
    for (checkbox, expected) in [
        (
            CheckboxModel::Checked,
            r#"<mt-checkbox v-model:checked="a" @update:checked="b" partial />"#,
        ),
        (
            CheckboxModel::ModelValue,
            r#"<mt-checkbox v-model="a" @update:model-value="b" partial />"#,
        ),
    ] {
        let edits = compile(source, &tag, rule, "a.html.twig", checkbox).expect("compile");
        assert_eq!(
            swlsp_rewrite::apply(source, &edits).expect("apply"),
            expected
        );
    }

    use Api::Prop;
    let source = r#"<mt-checkbox v-model:value="a" />"#;
    let old = r#"<mt-checkbox v-model:checked="a" />"#;
    let new = r#"<mt-checkbox v-model="a" />"#;
    let both = &[Prop("checked"), Prop("modelValue")][..];
    for (declared, checkbox, expected) in [
        (both, CheckboxModel::Checked, old),
        (both, CheckboxModel::ModelValue, new),
        (&[Prop("checked")], CheckboxModel::ModelValue, old),
        (&[Prop("modelValue")], CheckboxModel::Checked, new),
    ] {
        assert_eq!(leftovers_with(source, declared, checkbox).1, expected);
    }
}

#[test]
fn bindings_that_are_there_twice() {
    for (source, messages, expected) in [
        (
            r#"<mt-switch v-model="a" v-model="a" label="b" />"#,
            &["mt-switch binds 'v-model' twice"][..],
            r#"<mt-switch v-model="a" label="b" />"#,
        ),
        (
            r#"<mt-checkbox :model-value="a" :modelValue="a" @update:modelValue="b" @update:model-value="b" />"#,
            &[
                "mt-checkbox binds 'model-value' twice",
                "mt-checkbox binds '@update:model-value' twice",
            ],
            r#"<mt-checkbox :model-value="a" @update:modelValue="b" />"#,
        ),
        (
            r#"<mt-select v-model="a" v-model="b" />"#,
            &[
                "mt-select binds 'v-model' twice with different values; keep the one the field should use",
            ],
            r#"<mt-select v-model="a" v-model="b" />"#,
        ),
        (
            r#"<mt-text-field v-model.trim="a" v-model="a" />"#,
            &[
                "mt-text-field binds 'v-model' twice with different values; keep the one the field should use",
            ],
            r#"<mt-text-field v-model.trim="a" v-model="a" />"#,
        ),
        (
            r#"<mt-data-table v-model="a" v-model:page="b" />"#,
            &[],
            r#"<mt-data-table v-model="a" v-model:page="b" />"#,
        ),
        (
            r#"<sw-text-field v-model="a" v-model="a" />"#,
            &[],
            r#"<sw-text-field v-model="a" v-model="a" />"#,
        ),
    ] {
        let tag = twigquery::nodes(&swlsp_parser_twig::parse(source).root(), &[HTML_TAG]).remove(0);
        let found = duplicate_bindings(source, &tag);
        // From the last to the first, so that the ranges stay right.
        let mut result = source.to_owned();
        for edits in found.iter().rev().filter_map(|found| found.edits.as_ref()) {
            result = swlsp_rewrite::apply(&result, edits).expect("apply");
        }
        assert_eq!(
            found
                .iter()
                .map(|duplicate| &duplicate.message)
                .collect::<Vec<_>>(),
            messages
        );
        assert_eq!(result, expected);
    }
}
