//! What a schema change means for the rows that exist.

use swlsp_entityschema_model::{Column, ColumnChange, Decision, SchemaDiff};

/// Every change by which existing data is lost, in words.
///
/// The server calls every change to an existing column destructive. Here a
/// wider type, another default or a dropped index is not one.
///
/// The diff counts a renamed column as removed and added; `decisions` tell.
pub(super) fn losses(diff: &SchemaDiff, decisions: &[Decision]) -> Vec<String> {
    let new_name = |change: &ColumnChange, name: &str| {
        decisions
            .iter()
            .find(|decision| {
                decision.kind == "columnRename"
                    && decision.entity == change.entity
                    && decision.from == name
            })
            .map(|decision| decision.to.as_str())
    };
    let mut renamed = Vec::new();
    let mut result: Vec<String> = diff
        .removed_entities
        .iter()
        .map(|entity| format!("the table {} is dropped", entity.name))
        .collect();
    for change in &diff.removed_columns {
        let Some(before) = &change.before else {
            continue;
        };
        let Some(new_name) = new_name(change, &before.name) else {
            result.push(format!(
                "the column {}.{} is dropped",
                change.entity, before.name
            ));
            continue;
        };
        let after = diff
            .added_columns
            .iter()
            .filter(|added| added.entity == change.entity)
            .filter_map(|added| added.after.clone())
            .find(|after| after.name == new_name);
        renamed.push(ColumnChange {
            entity: change.entity.clone(),
            before: Some(before.clone()),
            after,
        });
    }
    for change in diff.changed_columns.iter().chain(&renamed) {
        if let (Some(before), Some(after)) = (&change.before, &change.after)
            && !holds(before, after)
        {
            result.push(format!(
                "{}.{} changes from {} to {}",
                change.entity, after.name, before.sql_type, after.sql_type
            ));
        }
    }
    for change in &diff.changed_primary_keys {
        result.push(format!("the primary key of {} changes", change.entity));
    }
    result
}

/// Whether every value of `before` fits into `after`.
fn holds(before: &Column, after: &Column) -> bool {
    let (from, from_length) = parts(&before.sql_type);
    let (to, to_length) = parts(&after.sql_type);
    // The length of an integer is only how wide it is shown.
    const INTEGER: [&str; 4] = ["TINYINT", "SMALLINT", "INT", "BIGINT"];
    const TEXT: [&str; 4] = ["VARCHAR", "TEXT", "MEDIUMTEXT", "LONGTEXT"];
    if from == to {
        return from_length == to_length
            || from == "VARCHAR" && from_length < to_length
            || INTEGER.contains(&from.as_str());
    }
    [TEXT, INTEGER].into_iter().any(|sizes| {
        let size = |name: &str| sizes.iter().position(|known| *known == name);
        matches!((size(&from), size(&to)), (Some(from), Some(to)) if from < to)
    })
}

/// `VARCHAR(255)` as its name and length.
fn parts(sql_type: &str) -> (String, Option<u64>) {
    let sql_type = sql_type.trim().to_uppercase();
    match sql_type.split_once('(') {
        Some((name, rest)) => (
            name.trim().to_owned(),
            rest.split(')')
                .next()
                .and_then(|length| length.trim().parse().ok()),
        ),
        None => (sql_type, None),
    }
}

/// The changes of `diff`, a few words each.
pub(super) fn describe(diff: &SchemaDiff) -> Vec<String> {
    let mut result = Vec::new();
    for (word, entities) in [
        ("new table", &diff.created_entities),
        ("removed table", &diff.removed_entities),
    ] {
        result.extend(
            entities
                .iter()
                .map(|entity| format!("{word} {}", entity.name)),
        );
    }
    for (word, columns) in [
        ("new column", &diff.added_columns),
        ("removed column", &diff.removed_columns),
        ("changed column", &diff.changed_columns),
    ] {
        for change in columns {
            if let Some(column) = change.after.as_ref().or(change.before.as_ref()) {
                result.push(format!("{word} {}.{}", change.entity, column.name));
            }
        }
    }
    for (word, indexes) in [
        ("new index", &diff.added_indexes),
        ("removed index", &diff.removed_indexes),
    ] {
        result.extend(
            indexes
                .iter()
                .map(|change| format!("{word} {}.{}", change.entity, change.index.name)),
        );
    }
    for (word, keys) in [
        ("new foreign key", &diff.added_foreign_keys),
        ("removed foreign key", &diff.removed_foreign_keys),
    ] {
        result.extend(
            keys.iter()
                .map(|change| format!("{word} {}.{}", change.entity, change.foreign_key.name)),
        );
    }
    result.extend(
        diff.changed_primary_keys
            .iter()
            .map(|change| format!("changed primary key of {}", change.entity)),
    );
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wider_types_hold_every_value() {
        let column = |sql_type: &str| Column {
            sql_type: sql_type.into(),
            ..Column::default()
        };
        for (before, after, expected) in [
            ("VARCHAR(255)", "VARCHAR(500)", true),
            ("VARCHAR(500)", "VARCHAR(255)", false),
            ("VARCHAR(255)", "LONGTEXT", true),
            ("LONGTEXT", "VARCHAR(255)", false),
            ("LONGTEXT", "JSON", false),
            ("INT(11)", "INT", true),
            ("INT(11)", "BIGINT(20)", true),
            ("INT(11)", "VARCHAR(255)", false),
            ("DATE", "DATETIME(3)", false),
        ] {
            assert_eq!(
                holds(&column(before), &column(after)),
                expected,
                "{before} {after}"
            );
        }
    }
}
