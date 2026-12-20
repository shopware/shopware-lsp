use swlsp_syntax::{TextRange, TextSize};

use crate::{Result, RewriteError};

/// Extend a declaration or statement to its indentation and adjacent whitespace.
/// Stop at comments, even when they belong to the following node's trivia.
pub fn removal_range(source: &str, range: TextRange) -> Result<TextRange> {
    let start = usize::from(range.start());
    let end = usize::from(range.end());
    let (Some(before), Some(after)) = (source.get(..start), source.get(end..)) else {
        return Err(RewriteError::InvalidRange {
            range,
            source_len: source.len() as u32,
        });
    };
    if range.is_empty() {
        return Ok(range);
    }
    let line = before.rfind('\n').map_or(0, |i| i + 1);
    let gap = after.len() - after.trim_start_matches([' ', '\t', '\r', '\n']).len();
    let (from, to) = if !before[line..].trim_matches([' ', '\t', '\r']).is_empty() {
        // The opening delimiter or a previous declaration shares our line.
        (before.trim_end_matches([' ', '\t']).len(), end)
    } else if gap == after.len() {
        (line, source.len())
    } else if let Some(last) = after[..gap].rfind('\n') {
        // Take the line break and blank lines but keep the next indentation.
        (line, end + last + 1)
    } else {
        // A following declaration or comment shares our line.
        (start, end + gap)
    };
    Ok(TextRange::new(
        TextSize::from(from as u32),
        TextSize::from(to as u32),
    ))
}
