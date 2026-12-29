//! Where a class stands in the chains it is part of, in a few words.

use std::collections::BTreeSet;

use swlsp_lsp::{BoxError, Context};
use swlsp_textutil::lowercase;

use super::lookup::{Chain, Entry, RunOrderLookup};

/// A method listening to more events than this gets one summary.
const EVENTS_PER_METHOD: usize = 3;

const NEVER: &str = "Never runs: ";

/// One place a class runs at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Position {
    /// The listener; empty for the class itself.
    pub method: String,
    pub title: String,
    /// What to ask the run order for.
    pub target: String,
}

impl RunOrderLookup {
    /// The places `class` runs at together with others, and the listeners of
    /// it that never run.
    pub(super) fn positions(&self, ctx: &Context, class: &str) -> Result<Vec<Position>, BoxError> {
        let mut request = self.request(ctx, class, true)?;
        let mut result: Vec<Position> = Vec::new();
        for chain in request.decorations_of_class() {
            result.extend(decoration(&chain));
        }
        let mut chains = Vec::new();
        request.member_of_tags(&mut chains)?;
        for chain in &chains {
            result.extend(tagged(chain));
        }
        // One lens tells that a class never runs.
        let mut told = BTreeSet::new();
        result.retain(|position| {
            !position.title.starts_with(NEVER) || told.insert(position.title.clone())
        });
        let Some(events) = self.events.clone() else {
            return Ok(result);
        };
        let mut listeners = Vec::new();
        for event in events.events_for_listener(class, "")? {
            ctx.check()?;
            listeners.extend(listening(&request.event(&events, &event.name)?));
        }
        let mut seen = BTreeSet::new();
        for index in 0..listeners.len() {
            let method = lowercase(&listeners[index].method);
            if !seen.insert(method.clone()) {
                continue;
            }
            let mut own: Vec<Position> = listeners[index..]
                .iter()
                .filter(|position| lowercase(&position.method) == method)
                .cloned()
                .collect();
            own.dedup_by(|left, right| left.title == right.title);
            if own.len() > EVENTS_PER_METHOD {
                own = vec![Position {
                    title: format!("Runs with others for {} events", own.len()),
                    target: format!("{class}::{}", own[0].method),
                    method: own[0].method.clone(),
                }];
            }
            result.extend(own);
        }
        Ok(result)
    }
}

/// Says that the class of the request never runs in `chain`.
fn never(chain: &Chain) -> Option<Position> {
    let entry = chain.inactive.iter().find(|entry| entry.target)?;
    Some(Position {
        method: String::new(),
        title: format!("{NEVER}{}", entry.reason.trim_end_matches('.')),
        target: chain.name.clone(),
    })
}

fn decoration(chain: &Chain) -> Option<Position> {
    let Some(position) = chain.entries.iter().position(|entry| entry.target) else {
        return never(chain);
    };
    let decorators = chain.entries.len() - 1;
    let short = short_name(&chain.name);
    let title = if position == decorators {
        match decorators {
            0 => return None,
            1 => "Wrapped by 1 decorator".to_owned(),
            count => format!("Wrapped by {count} decorators"),
        }
    } else if decorators == 1 {
        format!("The only decorator of {short}")
    } else if chain.entries[position].order_uncertain {
        format!("One of {decorators} decorators of {short}")
    } else {
        format!(
            "{} of {decorators} decorators of {short}",
            ordinal(position + 1)
        )
    };
    Some(Position {
        method: String::new(),
        title,
        target: chain.name.clone(),
    })
}

fn tagged(chain: &Chain) -> Option<Position> {
    let Some(position) = chain.entries.iter().position(|entry| entry.target) else {
        return never(chain);
    };
    let place = place(&chain.entries, position)?;
    Some(Position {
        method: String::new(),
        title: format!("Runs {place} of {} in {}", chain.entries.len(), chain.name),
        target: chain.name.clone(),
    })
}

fn listening(chain: &Chain) -> Vec<Position> {
    let short = short_name(&chain.name);
    let position = |entry: &Entry, title: String| Position {
        method: entry.method.clone(),
        title,
        target: chain.name.clone(),
    };
    let mut result = Vec::new();
    for entry in chain.inactive.iter().filter(|entry| entry.target) {
        let title = format!("{NEVER}{}", entry.reason.trim_end_matches('.'));
        result.push(position(entry, title));
    }
    let count = chain.entries.len();
    if count < 2 {
        return result;
    }
    for (index, entry) in chain.entries.iter().enumerate() {
        if entry.target {
            let title = match place(&chain.entries, index) {
                Some(place) => format!("Runs {place} of {count} for {short}"),
                None => format!("One of {count} listeners of {short}"),
            };
            result.push(position(entry, title));
        }
    }
    result
}

/// The place in a chain, a range where the order of equal priorities is an
/// assumption. `None` when nothing is known about it.
fn place(entries: &[Entry], position: usize) -> Option<String> {
    let entry = &entries[position];
    if entries.len() < 2 {
        return None;
    }
    if !entry.order_uncertain {
        return Some(ordinal(position + 1));
    }
    let tied = |other: &&Entry| other.priority == entry.priority;
    let first = position - entries[..position].iter().rev().take_while(tied).count();
    let last = position + entries[position + 1..].iter().take_while(tied).count();
    (first > 0 || last + 1 < entries.len())
        .then(|| format!("{} to {}", ordinal(first + 1), ordinal(last + 1)))
}

fn ordinal(number: usize) -> String {
    let suffix = match (number % 10, number % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{number}{suffix}")
}

fn short_name(name: &str) -> &str {
    name.rsplit('\\').next().unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(priorities: &[(i64, bool)]) -> Vec<Entry> {
        priorities
            .iter()
            .map(|(priority, order_uncertain)| Entry {
                priority: Some(*priority),
                order_uncertain: *order_uncertain,
                ..Entry::default()
            })
            .collect()
    }

    #[test]
    fn ordinals_follow_english_rules() {
        let names: Vec<_> = [1, 2, 3, 4, 11, 12, 13, 21, 102, 111]
            .into_iter()
            .map(ordinal)
            .collect();
        assert_eq!(
            names,
            [
                "1st", "2nd", "3rd", "4th", "11th", "12th", "13th", "21st", "102nd", "111th"
            ]
        );
    }

    #[test]
    fn an_assumed_order_gives_a_range() {
        let chain = entries(&[(9, false), (0, true), (0, true), (0, true), (-1, false)]);
        assert_eq!(place(&chain, 0).unwrap(), "1st");
        assert_eq!(place(&chain, 2).unwrap(), "2nd to 4th");
        assert_eq!(place(&chain, 4).unwrap(), "5th");
        assert_eq!(place(&entries(&[(0, true), (0, true)]), 1), None);
        assert_eq!(place(&entries(&[(0, false)]), 0), None);
    }
}
