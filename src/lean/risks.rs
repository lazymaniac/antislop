//! Selection and rendering of reviewer risks.
//!
//! The shipped rows live in `src/config/review_risks.toml`. Project overrides
//! are deliberately explicit at this checkpoint: production callers use the
//! `default_*`/`for_*` compatibility selectors until review-binding activates
//! the active project configuration.

use crate::config::{Config, RiskCheck, WorkKind};
use crate::lean::tasks::TaskContract;

/// Static-analysis risk IDs applied to the light `small-change` `code_quality`
/// gate (which checks formatting, compilation and lints without refactoring).
const LIGHT_CODE_QUALITY_RISKS: &[&str] = &["R181", "R183", "R184", "R186"];

fn render(check: &RiskCheck) -> (String, String) {
    (
        check.id.clone(),
        format!(
            crate::lean::prompts::template!(RISK_CHECK),
            problem = check.problem,
            detect = check.detect
        ),
    )
}

fn is_light_code_quality(task: &TaskContract) -> bool {
    task.kind == WorkKind::CodeQuality
        && task.quality_gate
        && task.summary.as_deref() == Some(crate::lean::prompts::LIGHT_CODE_QUALITY_GATE_SUMMARY)
}

fn task_pairs(checks: Vec<RiskCheck>, task: &TaskContract) -> Vec<(String, String)> {
    checks
        .iter()
        .filter(|check| {
            !is_light_code_quality(task) || LIGHT_CODE_QUALITY_RISKS.contains(&check.id.as_str())
        })
        .map(render)
        .collect()
}

/// Effective shipped-plus-project checks for one kind, in source order.
/// A configured key replaces the complete shipped list for that kind.
pub fn effective_for_kind(config: &Config, kind: WorkKind) -> Vec<(String, String)> {
    crate::config::effective_review_risks(config, kind)
        .iter()
        .map(render)
        .collect()
}

/// The immutable shipped checks for one kind, in source order.
pub fn default_for_kind(kind: WorkKind) -> Vec<(String, String)> {
    crate::config::shipped_review_risks()
        .get(&kind)
        .into_iter()
        .flatten()
        .map(render)
        .collect()
}

/// Effective checks for a task, including the light code-quality subset rule.
/// Custom IDs remain ordinary code-quality risks and are not added to the
/// light gate; only the four shipped static-analysis IDs can survive there.
pub fn effective_for_task(config: &Config, task: &TaskContract) -> Vec<(String, String)> {
    task_pairs(
        crate::config::effective_review_risks(config, task.kind),
        task,
    )
}

/// Shipped-only checks for a task. This is the legacy and preparatory-
/// checkpoint behavior; it does not read project overrides.
pub fn default_for_task(task: &TaskContract) -> Vec<(String, String)> {
    task_pairs(
        crate::config::shipped_review_risks()
            .get(&task.kind)
            .cloned()
            .unwrap_or_default(),
        task,
    )
}

/// Default-only compatibility adapter for existing kind consumers.
pub fn for_kind(kind: WorkKind) -> impl Iterator<Item = (String, String)> {
    default_for_kind(kind).into_iter()
}

/// Default-only compatibility adapter for existing task consumers.
pub fn for_task(task: &TaskContract) -> impl Iterator<Item = (String, String)> {
    default_for_task(task).into_iter()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn every_risk_has_exactly_one_kind_and_every_kind_has_risks() {
        let all: Vec<_> = WorkKind::ALL
            .into_iter()
            .flat_map(|kind| {
                crate::config::shipped_review_risks()
                    .get(&kind)
                    .into_iter()
                    .flatten()
                    .map(move |check| (kind, check))
            })
            .collect();
        let ids: BTreeSet<_> = all.iter().map(|(_, check)| check.id.as_str()).collect();
        assert_eq!(ids.len(), all.len(), "ids are unique");
        assert_eq!(all.len(), 92, "the shipped catalog has 92 rows");
        let shared: usize = WorkKind::ALL
            .into_iter()
            .map(|kind| default_for_kind(kind).len())
            .sum();
        assert_eq!(shared, all.len(), "no risk is left out or doubled");
        for kind in WorkKind::ALL {
            if kind == WorkKind::UiDesign {
                assert!(default_for_kind(kind).is_empty());
            } else {
                assert!(!default_for_kind(kind).is_empty(), "{kind:?} has no risks");
            }
        }
        let light_ids: Vec<_> = default_for_kind(WorkKind::CodeQuality)
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| LIGHT_CODE_QUALITY_RISKS.contains(&id.as_str()))
            .collect();
        assert_eq!(light_ids, LIGHT_CODE_QUALITY_RISKS);
    }

    fn config_with(extra: &str) -> Config {
        Config::from_toml(&format!(
            "{}\n{extra}",
            include_str!("../../examples/antislop.toml")
        ))
        .unwrap()
    }

    fn entry(kind: &str, id: &str, problem: &str, detect: &str) -> String {
        format!(
            "[[review_risks.{kind}]]\nid = \"{id}\"\nproblem = \"{problem}\"\ndetect = \"{detect}\"\n"
        )
    }

    fn task(kind: WorkKind) -> TaskContract {
        serde_json::from_value(serde_json::json!({
            "id": "risk-task",
            "title": "Risk task",
            "acceptance_criteria": [{"id": "C1", "text": "criteria"}],
            "goal": "goal",
            "change_kind": "none",
            "kind": kind
        }))
        .unwrap()
    }

    #[test]
    fn risk_overrides_replace_only_the_configured_kind() {
        let omitted = config_with("");
        assert_eq!(
            effective_for_kind(&omitted, WorkKind::Analysis),
            default_for_kind(WorkKind::Analysis)
        );

        let empty = config_with("[review_risks]\nanalysis = []\n");
        assert!(effective_for_kind(&empty, WorkKind::Analysis).is_empty());
        assert_eq!(
            effective_for_kind(&empty, WorkKind::Implementation),
            default_for_kind(WorkKind::Implementation)
        );

        let replacement = config_with(&format!(
            "{}{}{}",
            entry("analysis", "R086", "Edited problem", "Edited detection"),
            entry("analysis", "R900", "New problem", "New detection"),
            entry("ui_design", "R901", "UI problem", "UI detection")
        ));
        assert_eq!(
            effective_for_kind(&replacement, WorkKind::Analysis),
            vec![
                (
                    "R086".into(),
                    "Edited problem How to check: Edited detection".into()
                ),
                (
                    "R900".into(),
                    "New problem How to check: New detection".into()
                ),
            ]
        );
        assert_eq!(
            effective_for_kind(&replacement, WorkKind::UiDesign)[0].0,
            "R901"
        );
        assert!(default_for_kind(WorkKind::UiDesign).is_empty());
        assert_eq!(
            default_for_kind(WorkKind::Analysis)[0].1,
            "Errors in units, denominators, arithmetic, or transformations. How to check: Spot-check the reported calculations, units, and denominators against the stated inputs."
        );

        // A second Config has independent effective state; the shipped cache
        // is not mutated by either project's overrides.
        let second = config_with(&entry("analysis", "R902", "Other", "Other"));
        assert_eq!(effective_for_kind(&second, WorkKind::Analysis)[0].0, "R902");
        assert_eq!(
            effective_for_kind(&replacement, WorkKind::Analysis)[1].0,
            "R900"
        );
    }

    #[test]
    fn effective_task_selection_and_composition_keep_light_and_default_rules() {
        let config = config_with(&format!(
            "{}{}{}",
            entry("code_quality", "R181", "Edited static", "Edited check"),
            entry("code_quality", "R900", "Custom ordinary", "Custom check"),
            entry("code_quality", "R183", "Warnings", "Read warnings")
        ));
        let mut ordinary = task(WorkKind::CodeQuality);
        ordinary.change_kind = crate::lean::tasks::ChangeKind::Code;
        let selected = effective_for_task(&config, &ordinary);
        assert_eq!(
            selected
                .iter()
                .map(|(id, _)| id.as_str())
                .collect::<Vec<_>>(),
            ["R181", "R900", "R183"]
        );
        let composed = crate::lean::tasks::obligations_for(&ordinary, &selected);
        assert_eq!(
            composed
                .iter()
                .map(|(id, _)| id.as_str())
                .collect::<Vec<_>>(),
            ["goal", "C1", "R181", "R900", "R183"]
        );
        assert!(
            crate::lean::tasks::obligations(&ordinary)
                .iter()
                .all(|(id, _)| id != "R900")
        );

        let mut light = ordinary.clone();
        light.quality_gate = true;
        light.summary = Some(crate::lean::prompts::LIGHT_CODE_QUALITY_GATE_SUMMARY.into());
        assert_eq!(
            effective_for_task(&config, &light)
                .iter()
                .map(|(id, _)| id.as_str())
                .collect::<Vec<_>>(),
            ["R181", "R183"]
        );
        assert_eq!(
            default_for_task(&light)
                .iter()
                .map(|(id, _)| id.as_str())
                .collect::<Vec<_>>(),
            ["R181", "R183", "R184", "R186"]
        );
        assert_eq!(
            crate::lean::tasks::obligations(&light)
                .iter()
                .map(|(id, _)| id.as_str())
                .collect::<Vec<_>>(),
            ["goal", "C1", "R181", "R183", "R184", "R186"]
        );

        // The task reviewer is intentionally still default-only in this
        // checkpoint, even though a valid replacement Config exists.
        // `code_review_prompt` takes its list explicitly; this fixture
        // passes the same shipped-default selection the production
        // request captures at preparation until review-binding.
        let independent =
            crate::lean::tasks::reviewer_prompt("project", &light, "worker report", None);
        assert!(independent.contains("R184"), "{independent}");
        assert!(independent.contains("R186"), "{independent}");
        assert!(!independent.contains("Custom ordinary"), "{independent}");
        let code_review = crate::lean::tasks::code_review_prompt(
            "project",
            &light,
            "base",
            Some("result"),
            &[],
            &default_for_task(&light),
        );
        assert!(code_review.contains("R184"), "{code_review}");
        assert!(!code_review.contains("Custom ordinary"), "{code_review}");
    }
}
