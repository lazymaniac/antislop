//! The risk catalog of design §19, shared out among the kinds of work: each
//! entry belongs to the kind whose reviewer can settle it, so a reviewer
//! accounts only for the risks of its worker's domain.

use crate::config::WorkKind;
use std::sync::OnceLock;

/// `id<TAB>kind<TAB>problem<TAB>how to detect it`, one risk per line.
const CATALOGS: &[&str] = crate::lean::prompts::RISK_CATALOGS;

struct Risk {
    id: &'static str,
    kind: WorkKind,
    text: String,
}

fn risks() -> &'static [Risk] {
    static RISKS: OnceLock<Vec<Risk>> = OnceLock::new();
    RISKS.get_or_init(|| {
        CATALOGS
            .iter()
            .flat_map(|catalog| catalog.lines())
            .map(|line| {
                let mut fields = line.split('\t');
                let (id, kind, problem, detect) = (
                    fields.next().unwrap_or_default(),
                    fields.next().unwrap_or_default(),
                    fields.next().unwrap_or_default(),
                    fields.next().unwrap_or_default(),
                );
                Risk {
                    id,
                    kind: serde_json::from_value(kind.into())
                        .unwrap_or_else(|_| panic!("risk catalog: unknown kind {kind:?} for {id}")),
                    text: format!(
                        crate::lean::prompts::template!(RISK_CHECK),
                        problem = problem,
                        detect = detect
                    ),
                }
            })
            .collect()
    })
}

/// Static-analysis risk IDs applied to the light `small-change` `code_quality`
/// gate (which checks formatting, compilation and lints without refactoring).
const LIGHT_CODE_QUALITY_RISKS: &[&str] = &["R181", "R183", "R184", "R186"];

/// The catalog's risks for one kind of work, as `(id, text)`.
pub fn for_kind(kind: WorkKind) -> impl Iterator<Item = (String, String)> {
    risks()
        .iter()
        .filter(move |risk| risk.kind == kind)
        .map(|risk| (risk.id.to_owned(), risk.text.clone()))
}

/// The catalog's risks for a specific task contract. Light `small-change`
/// `code_quality` gates receive only the static-analysis subset so reviewers
/// are not asked to mark refactoring risks `n/a`.
pub fn for_task(task: &crate::lean::tasks::TaskContract) -> impl Iterator<Item = (String, String)> {
    let light_static_only = task.kind == WorkKind::CodeQuality
        && task.quality_gate
        && task.summary.as_deref() == Some(crate::lean::prompts::LIGHT_CODE_QUALITY_GATE_SUMMARY);
    let kind = task.kind;
    risks()
        .iter()
        .filter(move |risk| {
            risk.kind == kind && (!light_static_only || LIGHT_CODE_QUALITY_RISKS.contains(&risk.id))
        })
        .map(|risk| (risk.id.to_owned(), risk.text.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    const KINDS: [WorkKind; 15] = {
        use WorkKind::*;
        [
            Orchestration,
            Requirements,
            Options,
            Planning,
            Architecture,
            Dependencies,
            Implementation,
            CodeQuality,
            TestDesign,
            Testing,
            SecurityPerformance,
            Research,
            Writing,
            Analysis,
            Delivery,
        ]
    };

    #[test]
    fn every_risk_has_exactly_one_kind_and_every_kind_has_risks() {
        let ids: BTreeSet<_> = risks().iter().map(|risk| risk.id).collect();
        assert_eq!(ids.len(), risks().len(), "ids are unique");
        let shared: usize = KINDS.iter().map(|kind| for_kind(*kind).count()).sum();
        assert_eq!(shared, risks().len(), "no risk is left out or doubled");
        for kind in KINDS {
            assert!(for_kind(kind).next().is_some(), "{kind:?} has no risks");
        }
        let light_ids: Vec<_> = risks()
            .iter()
            .filter(|risk| {
                risk.kind == WorkKind::CodeQuality && LIGHT_CODE_QUALITY_RISKS.contains(&risk.id)
            })
            .map(|risk| risk.id)
            .collect();
        assert_eq!(light_ids, LIGHT_CODE_QUALITY_RISKS);
    }
}
