//! Decides which measured values a change is answerable for.

use super::metrics::{Function, Metrics};
use super::{Effect, Limits, Place, Rule};

pub(super) struct Measured {
    pub path: String,
    pub test: bool,
    pub before: Option<Metrics>,
    pub after: Option<Metrics>,
}

/// Functions that moved: the new one and the old one it was.
struct Moved<'a>(Vec<(&'a Function, &'a Function)>);

impl<'a> Moved<'a> {
    fn collect(files: &'a [Measured]) -> Self {
        let sides = files
            .iter()
            .map(|file| (functions(&file.before), functions(&file.after)));
        let mut left: Vec<&Function> = sides
            .clone()
            .flat_map(|(before, after)| unmatched(before, after))
            .collect();
        let mut arrived: Vec<&Function> = sides
            .flat_map(|(before, after)| unmatched(after, before))
            .collect();
        let mut moved = Self(Vec::new());
        moved.pair(&mut arrived, &mut left, |new, old| new.body == old.body);
        moved.pair(&mut arrived, &mut left, was_edited);
        moved
    }

    /// Pairs the functions for which `same` holds and takes them out.
    fn pair(
        &mut self,
        arrived: &mut Vec<&'a Function>,
        left: &mut Vec<&'a Function>,
        same: impl Fn(&Function, &Function) -> bool,
    ) {
        arrived.retain(|new| {
            let found = left.iter().position(|old| same(new, old));
            self.0.extend(found.map(|at| (*new, left.remove(at))));
            found.is_none()
        });
    }

    fn before(&self, function: &Function) -> Option<&'a Function> {
        let mut pairs = self.0.iter();
        let found = pairs.find(|(new, _)| std::ptr::eq(*new, function));
        found.map(|(_, old)| *old)
    }
}

/// The functions of `own` that have no counterpart in `others`.
fn unmatched<'a>(
    own: &'a [Function],
    others: &'a [Function],
) -> impl Iterator<Item = &'a Function> {
    let functions = own.iter().enumerate();
    let alone =
        functions.filter(|(index, function)| counterpart(own, *index, others, function).is_none());
    alone.map(|(_, function)| function)
}

/// Whether `new` is `old` with some lines changed: they share the name and at
/// least half of the lines.
fn was_edited(new: &Function, old: &Function) -> bool {
    let mut lines = old.body.clone();
    let shared = new.body.iter().filter(|line| {
        let at = lines.iter().position(|other| other == *line);
        at.map(|at| lines.swap_remove(at)).is_some()
    });
    new.name == old.name && shared.count() * 2 >= new.body.len().max(old.body.len())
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
    let moved = Moved::collect(files);
    let mut places = Vec::new();
    for file in files {
        let Some(after) = &file.after else { continue };
        places.extend(file_place(file, after, limits));
        for (index, function) in after.functions.iter().enumerate() {
            let base = counterpart(&after.functions, index, functions(&file.before), function)
                .or_else(|| moved.before(function));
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
    let values = |f: &Function| [f.lines, f.nesting, f.parameters, f.branches];
    let rules = [
        (Rule::FunctionLines, limits.max_function_lines, test),
        (Rule::Nesting, limits.max_nesting, false),
        (Rule::Parameters, limits.max_parameters, false),
        (Rule::Branches, limits.max_branches, false),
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
