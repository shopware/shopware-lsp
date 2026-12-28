//! The classes and placeholders an open document and the workspace declare.

use std::cmp::Reverse;

use swlsp_style::{
    ClassOccurrence, Index, class_declarations, extend_targets, generated_classes, literal_length,
    matches_generated, shares_style_area,
};
use swlsp_syntax::SyntaxNode;

use crate::modules::is_same_file;

/// Where class `name` is declared. The open document's live tree wins over
/// its index entry.
pub(crate) fn declarations(
    index: &Index,
    path: &str,
    root: &SyntaxNode,
    name: &str,
) -> swlsp_store::Result<Vec<ClassOccurrence>> {
    let mut result = index.declarations(name)?;
    result.retain(|declaration| !is_same_file(&declaration.file, path));
    result.extend(
        class_declarations(path, root)
            .into_iter()
            .filter(|declaration| declaration.name == name),
    );
    Ok(result)
}

/// Whether `current` is the target of an `@extend`, not a class of markup.
pub(crate) fn is_extended(path: &str, root: &SyntaxNode, current: &ClassOccurrence) -> bool {
    extend_targets(path, root)
        .iter()
        .any(|target| target.occurrence.range == current.range)
}

/// What an `@extend` in the document at `path` can mean by `name`.
pub(crate) struct ExtendedClass {
    /// Selectors spelling out the name.
    pub declared: Vec<ClassOccurrence>,
    /// Selectors that can generate the name, the most specific first.
    pub generated: Vec<ClassOccurrence>,
}

impl ExtendedClass {
    pub fn find(
        index: &Index,
        path: &str,
        root: &SyntaxNode,
        name: &str,
    ) -> swlsp_store::Result<Self> {
        let mut declared = declarations(index, path, root, name)?;
        declared.retain(|declaration| shares_style_area(&declaration.file, path));
        let mut generated = index.generated_declarations(name)?;
        generated.retain(|declaration| {
            !is_same_file(&declaration.file, path) && shares_style_area(&declaration.file, path)
        });
        generated.extend(
            generated_classes(path, root)
                .into_iter()
                .filter(|declaration| matches_generated(&declaration.name, name)),
        );
        generated.sort_by_key(|declaration| Reverse(literal_length(&declaration.name)));
        Ok(Self {
            declared,
            generated,
        })
    }

    pub fn is_missing(&self) -> bool {
        self.declared.is_empty() && self.generated.is_empty()
    }

    /// The declarations to show. A rule for the class alone or a selector
    /// generating it says more than one that styles it in some place
    /// (`.modal .btn`), and that more than `*__title`.
    pub fn best(self) -> Vec<ClassOccurrence> {
        let (specific, vague): (Vec<_>, Vec<_>) = self
            .generated
            .into_iter()
            .filter(|declaration| literal_length(&declaration.name) > 0)
            .partition(|declaration| !declaration.name.starts_with('*'));
        let (mut result, elsewhere): (Vec<_>, Vec<_>) = self
            .declared
            .into_iter()
            .partition(|declaration| declaration.is_alone || declaration.name.starts_with('%'));
        result.extend(most_specific(specific));
        if !result.is_empty() {
            result
        } else if !elsewhere.is_empty() {
            elsewhere
        } else {
            most_specific(vague)
        }
    }
}

/// `declarations` come with the most specific first.
fn most_specific(mut declarations: Vec<ClassOccurrence>) -> Vec<ClassOccurrence> {
    if let Some(best) = declarations
        .first()
        .map(|found| literal_length(&found.name))
    {
        declarations.retain(|declaration| literal_length(&declaration.name) == best);
    }
    declarations
}
