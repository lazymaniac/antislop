//! Feature preparation roles and execution-time delivery checks.
use super::*;
use crate::lean::prompts;

pub const FEATURE_SPECIALISTS: &[PredefinedAgent] = &[
    PredefinedAgent {
        id: "feature-analysis",
        kind: WorkKind::Analysis,
        title: prompts::FEATURE_ANALYSIS_TITLE,
        focus: prompts::FEATURE_ANALYSIS_FOCUS,
        required_for_code_changes: false,
    },
    PredefinedAgent {
        id: "feature-architecture",
        kind: WorkKind::Architecture,
        title: prompts::FEATURE_ARCHITECTURE_TITLE,
        focus: prompts::FEATURE_ARCHITECTURE_FOCUS,
        required_for_code_changes: false,
    },
    PredefinedAgent {
        id: "feature-ui-design",
        kind: WorkKind::UiDesign,
        title: prompts::FEATURE_UI_DESIGN_TITLE,
        focus: prompts::FEATURE_UI_DESIGN_FOCUS,
        required_for_code_changes: false,
    },
];

/// Work kinds that may be consulted on demand without a mandatory
/// `[routing.<kind>]` table: `Config::validate()` skips gate-route checks for
/// these kinds (existing user TOMLs must not break on upgrade), and consult
/// profile resolution falls back to the `research` route when no entry exists.
/// They are advisory: `consult_planning` accepts them, but
/// `require_planning_inputs` and `collect_planning_reports` never demand them.
/// `src/config/validation.rs` and `src/config.rs` reference this set; keep it
/// here because both already depend on `lean::tasks` (no new import cycle).
pub const ADVISORY_PLANNING_KINDS: &[WorkKind] = &[WorkKind::UiDesign];

pub const FEATURE_PLANNING_RULES: &str = prompts::FEATURE_PLANNING_RULES;

/// User-facing summary of a planning consultation specialist: what it does
/// and what it achieves for the plan, shown in the workbench Summary tab.
pub fn planning_role_summary(kind: WorkKind) -> Option<&'static str> {
    match kind {
        WorkKind::Analysis => Some(prompts::PLANNING_ANALYSIS_ROLE),
        WorkKind::Architecture => Some(prompts::PLANNING_ARCHITECTURE_ROLE),
        WorkKind::UiDesign => Some(prompts::PLANNING_UI_DESIGN_ROLE),
        _ => None,
    }
}

/// Check the selected feature's actual graph, excluding unchanged approved writers.
pub fn validate_feature_pipeline(
    tasks: &[TaskContract],
    preserved: &BTreeSet<String>,
) -> crate::Result<()> {
    let writers: Vec<_> = tasks
        .iter()
        .filter(|t| {
            t.changes_code()
                && !t.quality_gate
                && t.options_for.is_none()
                && !preserved.contains(&t.id)
        })
        .collect();
    if writers.is_empty() {
        return Ok(());
    }
    let preparation: Vec<_> = tasks
        .iter()
        .filter(|task| {
            !task.changes_code()
                && !task.quality_gate
                && FEATURE_SPECIALISTS
                    .iter()
                    .any(|a| a.kind == task.kind && a.kind != WorkKind::Delivery)
                && {
                    let dependencies = graph::dependencies_of(tasks, &task.id);
                    !writers
                        .iter()
                        .any(|writer| dependencies.contains(writer.id.as_str()))
                }
        })
        .collect();
    for kind in GATE_KINDS {
        crate::require(
            tasks
                .iter()
                .any(|task| task.quality_gate && task.kind == kind),
            &format!(
                "feature pipeline is missing runtime final {}; regenerate all three feature gates",
                work_kind_name(kind)
            ),
        )?;
    }
    for task in preparation
        .iter()
        .filter(|t| t.kind == WorkKind::Architecture && !preserved.contains(&t.id))
    {
        require_feature_inputs(
            tasks,
            task,
            preparation
                .iter()
                .copied()
                .filter(|t| t.kind == WorkKind::Analysis),
        )?;
    }
    for gate in tasks.iter().filter(|t| t.quality_gate) {
        require_feature_inputs(tasks, gate, writers.iter().copied())?;
    }
    for writer in writers {
        require_feature_inputs(
            tasks,
            writer,
            preparation
                .iter()
                .copied()
                .filter(|t| t.kind == WorkKind::Architecture),
        )?;
    }
    for delivery in tasks
        .iter()
        .filter(|t| t.kind == WorkKind::Delivery && !preserved.contains(&t.id))
    {
        require_feature_inputs(
            tasks,
            delivery,
            tasks.iter().filter(|t| t.kind != WorkKind::Delivery),
        )?;
    }
    Ok(())
}

fn require_feature_inputs<'a>(
    tasks: &[TaskContract],
    consumer: &TaskContract,
    producers: impl Iterator<Item = &'a TaskContract>,
) -> crate::Result<()> {
    let dependencies = graph::dependencies_of(tasks, &consumer.id);
    for producer in producers {
        crate::require(
            dependencies.contains(producer.id.as_str()),
            &format!(
                "feature pipeline task {} must depend on {} ({})",
                consumer.id,
                producer.id,
                work_kind_name(producer.kind)
            ),
        )?;
    }
    Ok(())
}

/// Complete authored specialist inputs for existing tests of gate mechanics.
/// Adds the forced two preparation specialists; advisory kinds like
/// `feature-ui-design` are not part of the gate-mechanics fixture.
#[cfg(test)]
pub(crate) fn feature_fixture(mut specs: Vec<TaskContract>) -> Vec<TaskContract> {
    if !specs.iter().any(TaskContract::changes_code) {
        return specs;
    }
    for agent in FEATURE_SPECIALISTS
        .iter()
        .filter(|a| !ADVISORY_PLANNING_KINDS.contains(&a.kind))
    {
        if specs.iter().any(|t| t.id == agent.id) {
            continue;
        }
        let dependencies: Vec<&str> = match agent.kind {
            WorkKind::Architecture => vec!["feature-analysis"],
            _ => vec![],
        };
        specs.push(serde_json::from_value(serde_json::json!({"id":agent.id,"title":agent.title,"goal":agent.focus,"kind":agent.kind,"change_kind":"none","depends_on":dependencies,"acceptance_criteria":[{"id":"C1","text":agent.focus}]})).unwrap());
    }
    for writer in specs
        .iter_mut()
        .filter(|t| t.changes_code() && !t.quality_gate && t.options_for.is_none())
    {
        if !writer
            .depends_on
            .iter()
            .any(|d| d == "feature-architecture")
        {
            writer.depends_on.push("feature-architecture".into());
        }
    }
    specs = with_options(with_feature_gates(specs));
    order_graph(specs).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Vec<TaskContract> {
        let writer = serde_json::from_value(serde_json::json!({"id":"writer","title":"Implement","goal":"Deliver behavior","kind":"implementation","change_kind":"code","acceptance_criteria":[{"id":"C1","text":"Behavior works"}]})).unwrap();
        feature_fixture(vec![writer])
    }
    #[test]
    fn planning_role_summary_covers_ui_design() {
        let specialist = FEATURE_SPECIALISTS
            .iter()
            .find(|agent| agent.id == "feature-ui-design")
            .expect("the UI Design specialist is registered in the pool");
        assert_eq!(specialist.kind, WorkKind::UiDesign);
        assert_eq!(specialist.title, "UI Design");
        assert!(!specialist.required_for_code_changes);
        assert!(!specialist.focus.trim().is_empty());
        let summary = planning_role_summary(WorkKind::UiDesign).expect("UI Design role summary");
        assert!(!summary.trim().is_empty());
        assert_eq!(summary, prompts::PLANNING_UI_DESIGN_ROLE);
    }

    #[test]
    fn ui_design_prompts_are_frontend_agnostic() {
        // No repository paths and no single framework names: the specialist
        // discovers the frontend stack from the target project itself.
        let forbidden = [
            "src/", "lean/", ".rs", ".tsx", ".jsx", "react", "vue", "svelte", "angular", "flutter",
            "swiftui", "swift", "jetpack", "compose", "electron", "gtk", "qt", "wpf", "terminal",
            "tui", "css", "html",
        ];
        for text in [
            prompts::PLANNING_UI_DESIGN_ROLE,
            prompts::PLANNING_UI_DESIGN_REPORT,
            prompts::FEATURE_UI_DESIGN_FOCUS,
            prompts::FEATURE_UI_DESIGN_TITLE,
        ] {
            let lower = text.to_lowercase();
            for term in forbidden {
                assert!(
                    !lower.contains(term),
                    "the UI Design prompts must stay frontend-agnostic; found {term:?} in {text:?}"
                );
            }
        }
    }

    #[test]
    fn full_pipeline_is_complete_ordered_and_idempotent() {
        let plan = fixture();
        validate_feature_pipeline(&plan, &BTreeSet::new()).unwrap();
        assert!(depends_transitively(
            &plan,
            "feature-architecture",
            "feature-analysis"
        ));
        assert!(depends_transitively(
            &plan,
            "writer",
            "feature-architecture"
        ));
        assert_eq!(plan, with_options(with_feature_gates(plan.clone())));
        assert_eq!(plan.iter().filter(|t| t.quality_gate).count(), 3);
    }
    #[test]
    fn preparation_and_delivery_are_optional_in_execution_but_declared_edges_are_required() {
        let plan = fixture();
        let mut execution: Vec<_> = plan
            .iter()
            .filter(|t| !FEATURE_SPECIALISTS.iter().any(|a| a.kind == t.kind))
            .cloned()
            .collect();
        let ids: BTreeSet<_> = execution.iter().map(|t| t.id.clone()).collect();
        for task in &mut execution {
            task.depends_on.retain(|id| ids.contains(id));
        }
        validate_feature_pipeline(&execution, &BTreeSet::new()).unwrap();
        for (consumer, producer) in [
            ("feature-architecture", "feature-analysis"),
            ("writer", "feature-architecture"),
        ] {
            let mut broken = plan.clone();
            broken
                .iter_mut()
                .find(|t| t.id == consumer)
                .unwrap()
                .depends_on
                .clear();
            let error = validate_feature_pipeline(&broken, &BTreeSet::new())
                .unwrap_err()
                .to_string();
            assert!(error.contains(consumer), "missing {producer}: {error}");
        }
    }
    #[test]
    fn preliminary_audits_cannot_replace_final_feature_gates() {
        let mut plan = fixture();
        let mut early = plan
            .iter()
            .find(|t| t.id == "security-performance-audit")
            .unwrap()
            .clone();
        early.id = "early-security".into();
        early.quality_gate = false;
        early.depends_on.clear();
        plan.push(early);
        let plan = with_feature_gates(plan);
        assert_eq!(
            plan.iter()
                .filter(|t| t.kind == WorkKind::SecurityPerformance)
                .count(),
            2
        );
        let missing_final: Vec<_> = plan
            .iter()
            .filter(|t| !(t.quality_gate && t.kind == WorkKind::SecurityPerformance))
            .cloned()
            .collect();
        let error = validate_feature_pipeline(&missing_final, &BTreeSet::new())
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("runtime final security_performance"),
            "{error}"
        );
        assert!(depends_transitively(
            &plan,
            "security-performance-audit",
            "writer"
        ));
        assert!(depends_transitively(
            &plan,
            "security-performance-audit",
            "code-quality"
        ));
    }
    #[test]
    fn preserved_approved_writers_do_not_acquire_retroactive_requirements() {
        let writer = fixture().into_iter().find(|t| t.id == "writer").unwrap();
        validate_feature_pipeline(&[writer], &BTreeSet::from(["writer".into()])).unwrap();
    }
}
