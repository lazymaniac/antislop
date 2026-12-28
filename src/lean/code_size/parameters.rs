//! Counts what a caller has to pass.

/// Byte length of the bracket group that `text` starts with.
pub(super) fn group_end(text: &str) -> Option<usize> {
    let mut depth = 0i32;
    for (at, c) in text.char_indices() {
        depth += i32::from("([{".contains(c)) - i32::from(")]}".contains(c));
        if depth == 0 {
            return Some(at + c.len_utf8());
        }
    }
    None
}

/// Counts the arguments of the first group in `signature`, or of a bare
/// `name a, b` header.
pub(super) fn count(signature: &str) -> usize {
    let text = skip_generics(signature.trim_start());
    if !text.starts_with('(') {
        let bare = !text.is_empty() && text.starts_with(|c: char| c.is_alphabetic() || c == '&');
        return usize::from(bare && signature.starts_with(' ')) * (text.matches(',').count() + 1);
    }
    let Some(end) = group_end(text) else {
        return 0;
    };
    split(&text[1..end - 1])
        .into_iter()
        .filter(|argument| !is_receiver(argument))
        .count()
}

fn skip_generics(text: &str) -> &str {
    let mut depth = 0i32;
    if !text.starts_with(['<', '[']) {
        return text;
    }
    let mut previous = ' ';
    for (at, c) in text.char_indices() {
        let arrow = c == '>' && matches!(previous, '-' | '=');
        depth += i32::from("<[".contains(c)) - i32::from(">]".contains(c) && !arrow);
        if depth == 0 {
            return text[at + 1..].trim_start();
        }
        previous = c;
    }
    text
}

/// `text` without the types in `<…>` that it starts with.
pub(super) fn skip_angles(text: &str) -> &str {
    match text.starts_with('<') {
        true => skip_generics(text),
        false => text,
    }
}

fn split(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    let mut previous = ' ';
    for (at, c) in text.char_indices() {
        match c {
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            '>' if !matches!(previous, '-' | '=') => depth -= 1,
            ',' if depth <= 0 => {
                parts.push(text[start..at].trim());
                start = at + 1;
            }
            _ => {}
        }
        previous = c;
    }
    parts.push(text[start..].trim());
    parts.retain(|part| !part.is_empty());
    parts
}

fn is_receiver(argument: &str) -> bool {
    let name = argument.split([':', '=']).next().unwrap_or(argument);
    let lifetime = |word: &str| word.starts_with('\'');
    let mut words = name
        .split(|c: char| c == '&' || c.is_whitespace())
        .filter(|word| !word.is_empty() && *word != "mut" && !lifetime(word));
    let receiver = matches!(words.next(), Some("self" | "cls" | "this")) && words.next().is_none();
    receiver || matches!(argument, "*" | "/" | "void" | "...")
}

/// Space-separated items of the group that `text` starts with.
pub(super) fn items(text: &str) -> Vec<&str> {
    let end = group_end(text).unwrap_or(text.len());
    let inner = text.get(1..end.saturating_sub(1)).unwrap_or_default();
    let mut items = Vec::new();
    let mut rest = inner.trim_start();
    while !rest.is_empty() {
        let length = if rest.starts_with(['(', '[', '{']) {
            group_end(rest).unwrap_or(rest.len())
        } else {
            rest.find(char::is_whitespace).unwrap_or(rest.len())
        };
        items.push(&rest[..length]);
        rest = rest[length..].trim_start();
    }
    items.retain(|item| !item.starts_with('&') && !item.starts_with("->"));
    items
}
