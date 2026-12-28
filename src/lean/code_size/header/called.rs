//! Recognizes a function that no word introduces, only its name and arguments.

use super::{Header, STATEMENTS, annotations_end, begins_other, is_name, is_path, words};
use crate::lean::code_size::extent::{self, Body};
use crate::lean::code_size::mask::Line;
use crate::lean::code_size::parameters;

/// `type name(args) modifiers {`.
///
/// Inside another function (`local`) this is mostly a macro that takes a
/// block, unless its argument list is empty.
pub(in crate::lean::code_size) fn called(
    lines: &[Line],
    start: usize,
    local: bool,
) -> Option<Header> {
    let (name, open) = called_name(&lines[start].text)?;
    if local && !lines[start].text[open..].starts_with("()") {
        return None;
    }
    let signature = extent::signature(lines, start, true);
    let group = signature.text.get(open..)?;
    if !matches!(signature.body, Body::Braces { .. }) || !opens_body(group)? {
        return None;
    }
    Some(Header {
        name: name.to_owned(),
        parameters: parameters::count(group),
        end: extent::end(lines, start, &signature.body)?,
    })
}

/// The name in `type name(` and where its arguments open.
fn called_name(line: &str) -> Option<(&str, usize)> {
    let annotated = line.starts_with('@');
    let skipped = if annotated { annotations_end(line) } else { 0 };
    let open = skipped + line[skipped..].find('(')?;
    let before = without_types(line[skipped..open].trim_end());
    let at = before
        .rfind(|c: char| !is_path(c) && c != '#')
        .map_or(0, |at| at + 1);
    let (lead, name) = before.split_at_checked(at)?;
    let named = name.starts_with(|c: char| is_name(c) || "~#".contains(c));
    let states = lead.trim().is_empty() && STATEMENTS.contains(&name);
    (named && !states && may_be_type(lead)).then_some((name, open))
}

/// `before` without the types in `name<T>`.
fn without_types(before: &str) -> &str {
    let mut depth = 0i32;
    for (at, c) in before.char_indices().rev() {
        depth += i32::from(c == '>') - i32::from(c == '<');
        if depth <= 0 {
            let types = c == '<';
            return if types {
                before[..at].trim_end()
            } else {
                before
            };
        }
    }
    before
}

/// Whether modifiers and a type may read like `lead`. A `?` that follows a
/// type belongs to it, any other one is a choice.
fn may_be_type(lead: &str) -> bool {
    !lead.contains(['=', '(', ')', '@', '#', '"', '+', '|', '!', '}'])
        && !lead.contains(" ?")
        && !words(lead).any(begins_other)
}

/// Whether what follows the arguments may stand between a header and its body.
fn opens_body(group: &str) -> Option<bool> {
    let after = group.get(parameters::group_end(group)?..)?.trim();
    Some(!after.contains('=') && !after.starts_with(['.', ',', ')', '?', '&', '|']))
}
