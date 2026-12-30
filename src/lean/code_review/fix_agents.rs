//! Which agents a fix of the marked findings needs, and why.

use super::Source;
use crate::config::WorkKind;
use crate::lean::tasks::{AgentSet, OptionalAgent};
use serde::Serialize;
use std::collections::HashSet;

/// The most files that still make a small change.
const SMALL_FILES: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Recommendation {
    pub agents: AgentSet,
    /// One sentence.
    pub reason: &'static str,
}

/// From where each marked finding comes and which file it names; `None`
/// without a marked finding.
pub fn recommend(marked: &[(Source, Option<&str>)]) -> Option<Recommendation> {
    if marked.is_empty() {
        return None;
    }
    let all = AgentSet::default();
    let files = marked.iter().filter_map(|(_, path)| *path);
    let (agents, reason) = if marked.iter().any(|(source, _)| secures(*source)) {
        (
            all.without(OptionalAgent::Options),
            "A marked finding comes from a security check or a security and performance risk or gate.",
        )
    } else if marked
        .iter()
        .all(|(source, _)| *source == Source::Dependency)
    {
        (
            all.without(OptionalAgent::SecurityPerformance),
            "All marked findings are about dependencies, and a newer version has to keep the behavior.",
        )
    } else if files.collect::<HashSet<_>>().len() <= SMALL_FILES {
        (
            small_change(),
            "The marked findings are in at most three files.",
        )
    } else if marked.iter().all(|(source, _)| restructures(*source)) {
        (
            all.without(OptionalAgent::SecurityPerformance),
            "All marked findings are about size, hygiene or code quality.",
        )
    } else {
        (
            all,
            "The marked findings are in more than three files and go beyond code structure.",
        )
    };
    Some(Recommendation { agents, reason })
}

fn small_change() -> AgentSet {
    AgentSet::from_iter([
        OptionalAgent::Options,
        OptionalAgent::StaticChecks,
        OptionalAgent::Testing,
        OptionalAgent::FinalAudit,
    ])
}

fn secures(source: Source) -> bool {
    matches!(
        source,
        Source::Security
            | Source::Risk(WorkKind::SecurityPerformance)
            | Source::Gate(WorkKind::SecurityPerformance)
    )
}

/// Whether a fix of such a finding keeps the behaviour.
fn restructures(source: Source) -> bool {
    matches!(
        source,
        Source::Size
            | Source::Hygiene
            | Source::Risk(WorkKind::CodeQuality)
            | Source::Gate(WorkKind::CodeQuality)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOUR: [&str; 4] = ["a.rs", "b.rs", "c.rs", "d.rs"];
    const STRUCTURE: [Source; 4] = [
        Source::Size,
        Source::Hygiene,
        Source::Risk(WorkKind::CodeQuality),
        Source::Gate(WorkKind::CodeQuality),
    ];
    const SECURED: &str =
        "analysis, architecture, code_quality, testing, security_performance, final_audit";
    const BEHAVIOR_KEPT: &str =
        "analysis, architecture, options, code_quality, testing, final_audit";
    const SMALL: &str = "options, static_checks, testing, final_audit";

    fn agents(marked: &[(Source, Option<&str>)]) -> String {
        recommend(marked).unwrap().agents.to_string()
    }

    /// One finding of `source` in each of `paths`.
    fn each(source: Source, paths: &[&'static str]) -> Vec<(Source, Option<&'static str>)> {
        paths.iter().map(|path| (source, Some(*path))).collect()
    }

    #[test]
    fn nothing_marked_gets_no_recommendation() {
        assert_eq!(recommend(&[]), None);
    }

    #[test]
    fn a_security_risk_or_gate_outweighs_few_and_many_files() {
        for source in [
            Source::Security,
            Source::Risk(WorkKind::SecurityPerformance),
            Source::Gate(WorkKind::SecurityPerformance),
        ] {
            assert_eq!(agents(&[(source, None)]), SECURED);
            let mut marked = each(Source::Size, &FOUR);
            marked.push((source, Some("a.rs")));
            assert_eq!(agents(&marked), SECURED);
        }
    }

    #[test]
    fn upgrades_alone_have_to_keep_the_behavior() {
        let mut marked = each(Source::Dependency, &FOUR[..1]);
        assert_eq!(agents(&marked), BEHAVIOR_KEPT);
        marked.push((Source::Security, Some("a.rs")));
        assert_eq!(agents(&marked), SECURED);
    }

    #[test]
    fn three_files_are_a_small_change_and_four_are_not() {
        let mut marked = each(Source::Command, &FOUR[..3]);
        marked.push((Source::Command, Some("a.rs")));
        marked.push((Source::Command, None));
        assert_eq!(agents(&marked), SMALL);
        marked.push((Source::Command, Some("d.rs")));
        assert_eq!(agents(&marked), AgentSet::default().to_string());
    }

    #[test]
    fn findings_on_structure_alone_keep_the_behavior() {
        let marked: Vec<_> = STRUCTURE.into_iter().zip(FOUR.map(Some)).collect();
        assert_eq!(agents(&marked), BEHAVIOR_KEPT);
    }

    #[test]
    fn one_finding_beyond_structure_needs_every_default_agent() {
        for source in [
            Source::Command,
            Source::Risk(WorkKind::Testing),
            Source::Gate(WorkKind::Testing),
            Source::Risk(WorkKind::Implementation),
        ] {
            let mut marked = each(Source::Size, &FOUR);
            marked.push((source, None));
            let all = AgentSet::default().to_string();
            assert_eq!(agents(&marked), all, "{source:?}");
        }
    }
}
