//! Decides which measured values a change is answerable for.

use super::metrics::{Function, Metrics};
use super::{Effect, Limits, Place, Rule};

pub(super) struct Measured {
    pub path: String,
    pub test: bool,
    pub before: Option<Metrics>,
    pub after: Option<Metrics>,
}

/// Functions that left their place; one of them may have moved elsewhere.
struct Moved<'a>(Vec<&'a Function>);

impl<'a> Moved<'a> {
    fn collect(files: &'a [Measured]) -> Self {
        let left = files.iter().flat_map(|file| {
            let after = functions(&file.after);
            let before = functions(&file.before);
            before.iter().enumerate().filter(move |(index, function)| {
                counterpart(before, *index, after, function).is_none()
            })
        });
        Self(left.map(|(_, function)| function).collect())
    }

    fn take(&mut self, function: &Function) -> Option<&'a Function> {
        let same_body = self.0.iter().position(|old| old.body == function.body);
        let found =
            same_body.or_else(|| self.0.iter().position(|old| old.name == function.name))?;
        Some(self.0.remove(found))
    }
}

fn functions(metrics: &Option<Metrics>) -> &[Function] {
    metrics.as_ref().map_or(&[], |metrics| &metrics.functions)
}

fn same_place(left: &Function, right: &Function) -> bool {
    left.name == right.name && left.parent == right.parent
}

/// The function in `others` that stands where `function` stands in `own`.
fn counterpart<'a>(
    own: &[Function],
    index: usize,
    others: &'a [Function],
    function: &Function,
) -> Option<&'a Function> {
    let earlier = own[..index]
        .iter()
        .filter(|other| same_place(other, function))
        .count();
    others
        .iter()
        .filter(|other| same_place(other, function))
        .nth(earlier)
}

pub(super) fn places(files: &[Measured], limits: &Limits) -> Vec<Place> {
    let mut moved = Moved::collect(files);
    let mut places = Vec::new();
    for file in files {
        let Some(after) = &file.after else { continue };
        places.extend(file_place(file, after, limits));
        for (index, function) in after.functions.iter().enumerate() {
            let base = counterpart(&after.functions, index, functions(&file.before), function)
                .or_else(|| moved.take(function));
            places.extend(function_places(file, function, base, limits));
        }
    }
    places
}

fn file_place(file: &Measured, after: &Metrics, limits: &Limits) -> Option<Place> {
    let base = file.before.as_ref().map(|before| before.lines);
    let effect = effect(after.lines, base, limits.max_file_lines, file.test)?;
    Some(Place {
        path: file.path.clone(),
        line: 1,
        function: None,
        rule: Rule::FileLines,
        value: after.lines,
        limit: limits.max_file_lines,
        base,
        effect,
    })
}

fn function_places(
    file: &Measured,
    function: &Function,
    base: Option<&Function>,
    limits: &Limits,
) -> Vec<Place> {
    let test = file.test || function.test;
    let values = |f: &Function| [f.lines, f.nesting, f.parameters];
    let rules = [
        (Rule::FunctionLines, limits.max_function_lines, test),
        (Rule::Nesting, limits.max_nesting, false),
        (Rule::Parameters, limits.max_parameters, false),
    ];
    let place = |(index, (rule, limit, lenient))| {
        let value = values(function)[index];
        let base = base.map(|base| values(base)[index]);
        Some(Place {
            path: file.path.clone(),
            line: function.line,
            function: Some(function.name.clone()),
            rule,
            value,
            limit,
            base,
            effect: effect(value, base, limit, lenient)?,
        })
    };
    rules.into_iter().enumerate().filter_map(place).collect()
}

fn effect(value: usize, base: Option<usize>, limit: usize, lenient: bool) -> Option<Effect> {
    let base = base.unwrap_or_default();
    if value <= limit || value <= base {
        None
    } else if lenient || base > limit {
        Some(Effect::Note)
    } else {
        Some(Effect::Fix)
    }
}
