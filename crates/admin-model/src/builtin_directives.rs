//! Vue's language-level directives, as documented at
//! <https://vuejs.org/api/built-in-directives.html>.

/// A directive that Vue itself provides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VueBuiltinDirective {
    /// The name without `v-`.
    pub name: &'static str,
    /// The snippet for the value; empty for a directive without one.
    pub value: &'static str,
    /// Markdown shown in completion and hover.
    pub documentation: &'static str,
}

impl VueBuiltinDirective {
    /// The documentation with a link to the Vue reference.
    pub fn markdown(&self) -> String {
        format!(
            "**Vue directive** `v-{name}`\n\n{}\n\n[Vue documentation](https://vuejs.org/api/built-in-directives.html#v-{name})",
            self.documentation,
            name = self.name
        )
    }
}

const fn directive(
    name: &'static str,
    value: &'static str,
    documentation: &'static str,
) -> VueBuiltinDirective {
    VueBuiltinDirective {
        name,
        value,
        documentation,
    }
}

/// Every built-in directive, the most used in Administration templates first.
pub const VUE_BUILTIN_DIRECTIVES: &[VueBuiltinDirective] = &[
    directive(
        "if",
        "$0",
        "Renders the element only while the expression is truthy. The element is created and destroyed on every change; use `v-show` for frequent toggling.",
    ),
    directive(
        "else",
        "",
        "Renders the element when the `v-if` or `v-else-if` of the element right before it does not apply.",
    ),
    directive(
        "else-if",
        "$0",
        "Renders the element when the `v-if` or `v-else-if` of the element right before it does not apply and the expression is truthy.",
    ),
    directive(
        "for",
        "${1:item} in ${2:items}",
        "Renders the element once per entry of an array, object, number, string or iterable: `item in items` or `(item, index) in items`. Give every entry a unique `:key`.\n\n`v-if` on the same element is evaluated first and cannot use the loop variable.",
    ),
    directive(
        "model",
        "$0",
        "Two-way binding on a form input or a component. Modifiers: `.lazy`, `.number`, `.trim`.",
    ),
    directive(
        "show",
        "$0",
        "Toggles the visibility of the element with the CSS property `display`. The element always stays in the DOM.",
    ),
    directive(
        "bind",
        "$0",
        "Binds an attribute or prop to an expression, `v-bind:name` or `:name` for short. Without a name, it binds every entry of an object.",
    ),
    directive(
        "on",
        "$0",
        "Listens to an event, `v-on:name` or `@name` for short. Without a name, it takes an object of listeners.",
    ),
    directive(
        "html",
        "$0",
        "Sets the inner HTML of the element. Only use it on trusted or sanitized content, because it can lead to cross-site scripting.",
    ),
    directive("text", "$0", "Sets the text content of the element."),
    directive(
        "slot",
        "$0",
        "Provides the content of a slot and receives its props, `v-slot:name` or `#name` for short. Only valid on `<template>` and on components.",
    ),
    directive(
        "once",
        "",
        "Renders the element once and skips every later update.",
    ),
    directive(
        "memo",
        "[$0]",
        "Skips updates of the element while no value of the array changes. Together with `v-for`, both must be on the same element.",
    ),
    directive(
        "pre",
        "",
        "Skips compilation of the element and its children, so `{{ }}` is rendered as it is written.",
    ),
    directive(
        "cloak",
        "",
        "Is removed once the component is mounted, so that CSS can hide a template that is not compiled yet.",
    ),
];

/// The built-in directive with `name`, written without `v-`.
pub fn vue_builtin_directive(name: &str) -> Option<&'static VueBuiltinDirective> {
    let name = name.trim();
    VUE_BUILTIN_DIRECTIVES
        .iter()
        .find(|directive| directive.name.eq_ignore_ascii_case(name))
}

/// Whether Vue itself provides the directive `name`.
pub fn is_vue_builtin_directive(name: &str) -> bool {
    vue_builtin_directive(name).is_some()
}
