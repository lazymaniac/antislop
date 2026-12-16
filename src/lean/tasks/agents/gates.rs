use super::*;
use crate::lean::prompts;

/// Retired canonical gate IDs retained so stored plans re-finalized under a
/// new rigor reconnect consumers to the active gate pipeline cleanly.
const LEGACY_GATE_IDS: &[&str] = &[
    "quality-refactoring",
    "static-analyzer",
    "security-auditor",
    "performance-auditor",
    "integration-gate",
];

pub(super) struct GatePlan {
    prerequisites: Vec<String>,
    deferred: bool,
    code_quality: Option<String>,
    light_code_quality: bool,

    ordered: Vec<(&'static PredefinedAgent, String)>,
}

impl GatePlan {
    pub(super) fn new(
        tasks: &mut [TaskContract],
        mut ordered: Vec<&'static PredefinedAgent>,
        team_gates: &[WorkKind],
        light_code_quality: bool,
    ) -> Self {
        ordered.sort_by_key(|agent| GATE_KINDS.iter().position(|kind| *kind == agent.kind));
        let mut ids = tasks.iter().map(|task| task.id.clone()).collect();
        let ordered: Vec<_> = ordered
            .into_iter()
            .map(|agent| (agent, reserve_task_id(agent.id, &mut ids)))
            .collect();
        retarget_checkpoints(tasks, team_gates, &ordered);
        let referenced: BTreeSet<_> = ordered.iter().map(|(_, id)| id.clone()).collect();
        let (placed, upstream) = upstream_tasks(tasks, referenced);
        Self {
            deferred: tasks
                .iter()
                .any(|task| task.changes_code() && task.deferred),
            // An explicitly referenced checkpoint follows all upstream work,
            // including read-only reviews, but never its own consumers.
            prerequisites: if placed {
                upstream.iter().map(|task| task.id.clone()).collect()
            } else {
                writer_ids(tasks)
            },
            code_quality: None,
            light_code_quality,

            ordered,
        }
    }

    pub(super) fn after_all_writers(mut self, tasks: &[TaskContract]) -> Self {
        self.prerequisites = writer_ids(tasks);
        self
    }

    pub(super) fn next(&mut self) -> Option<TaskContract> {
        if self.ordered.is_empty() {
            return None;
        }
        let (agent, id) = self.ordered.remove(0);
        let dependencies = self.dependencies(agent.kind, &id);
        let description = gate_description(agent, self.light_code_quality);
        let mut task = gate_task(agent, id, dependencies, description);
        task.deferred = self.deferred;
        Some(task)
    }

    fn dependencies(&mut self, kind: WorkKind, id: &str) -> Vec<String> {
        let mut dependencies = self.prerequisites.clone();
        match kind {
            WorkKind::CodeQuality if !self.light_code_quality => {
                self.code_quality = Some(id.to_owned());
            }
            WorkKind::CodeQuality => {}
            _ => dependencies.extend(self.code_quality.iter().cloned()),
        }
        dependencies
    }
}

/// Resolve disabled or retired gate checkpoints to the effective checks, using their actual
/// reserved ids so authored name collisions cannot bypass a gate.
fn retarget_checkpoints(
    tasks: &mut [TaskContract],
    team_gates: &[WorkKind],
    generated: &[(&PredefinedAgent, String)],
) {
    let disabled: BTreeSet<_> = PREDEFINED_AGENT_POOL
        .iter()
        .filter(|agent| GATE_KINDS.contains(&agent.kind) && !team_gates.contains(&agent.kind))
        .map(|agent| agent.id)
        .chain(LEGACY_GATE_IDS.iter().copied())
        .collect();
    let authored: BTreeSet<_> = tasks.iter().map(|task| task.id.clone()).collect();
    let enabled: Vec<_> = tasks
        .iter()
        .filter(|task| team_gates.contains(&task.kind))
        .map(|task| task.id.clone())
        .chain(generated.iter().map(|(_, id)| id.clone()))
        .collect();
    if enabled.is_empty() || !tasks.iter().any(TaskContract::changes_code) {
        return;
    }
    for task in tasks {
        let mut dependencies = Vec::new();
        for id in &task.depends_on {
            let replacements = if disabled.contains(id.as_str()) && !authored.contains(id) {
                enabled.as_slice()
            } else {
                std::slice::from_ref(id)
            };
            for dependency in replacements {
                if !dependencies.contains(dependency) {
                    dependencies.push(dependency.clone());
                }
            }
        }
        task.depends_on = dependencies;
    }
}

fn upstream_tasks(
    tasks: &[TaskContract],
    referenced: BTreeSet<String>,
) -> (bool, Vec<TaskContract>) {
    let mut downstream = referenced;
    loop {
        let before = downstream.len();
        for task in tasks {
            if task.depends_on.iter().any(|id| downstream.contains(id)) {
                downstream.insert(task.id.clone());
            }
        }
        if downstream.len() == before {
            break;
        }
    }
    let placed = tasks
        .iter()
        .any(|task| task.options_for.is_none() && downstream.contains(&task.id));
    let upstream = tasks
        .iter()
        .filter(|task| task.options_for.is_none() && !downstream.contains(&task.id))
        .cloned()
        .collect();
    (placed, upstream)
}

fn writer_ids(tasks: &[TaskContract]) -> Vec<String> {
    tasks
        .iter()
        .filter(|task| task.changes_code())
        .map(|task| task.id.clone())
        .collect()
}

struct GateDescription {
    focus: &'static str,
    summary: &'static str,
    reviewer_summary: &'static str,
    audit: bool,
}

fn gate_description(agent: &PredefinedAgent, light_code_quality: bool) -> GateDescription {
    let (focus, summary, reviewer_summary) = gate_summaries(agent, light_code_quality);
    GateDescription {
        focus,
        summary,
        reviewer_summary,
        audit: is_audit(agent.kind),
    }
}

fn gate_summaries(
    agent: &PredefinedAgent,
    light_code_quality: bool,
) -> (&'static str, &'static str, &'static str) {
    match agent.kind {
        WorkKind::CodeQuality if light_code_quality => (
            prompts::LIGHT_CODE_QUALITY_FOCUS,
            prompts::LIGHT_CODE_QUALITY_GATE_SUMMARY,
            prompts::LIGHT_CODE_QUALITY_REVIEW_SUMMARY,
        ),
        WorkKind::CodeQuality => (
            agent.focus,
            prompts::CODE_QUALITY_GATE_SUMMARY,
            prompts::CODE_QUALITY_REVIEW_SUMMARY,
        ),
        WorkKind::Testing => (
            agent.focus,
            prompts::TESTING_GATE_SUMMARY,
            prompts::TESTING_REVIEW_SUMMARY,
        ),
        WorkKind::SecurityPerformance => (
            agent.focus,
            prompts::SECURITY_PERFORMANCE_GATE_SUMMARY,
            prompts::AUDIT_REVIEW_SUMMARY,
        ),
        _ => (agent.focus, agent.title, agent.focus),
    }
}

fn is_audit(kind: WorkKind) -> bool {
    kind == WorkKind::SecurityPerformance
}

fn gate_task(
    agent: &PredefinedAgent,
    id: String,
    depends_on: Vec<String>,

    description: GateDescription,
) -> TaskContract {
    TaskContract {
        change_kind: if description.audit {
            ChangeKind::None
        } else {
            ChangeKind::Code
        },
        outputs: Vec::new(),
        delivery: None,
        deferred: false,
        quality_gate: true,
        integration_batch: false,
        acceptance_criteria: Vec::new(),
        options_for: None,
        open_decisions: None,
        planning_inputs: Vec::new(),
        result_inputs: Vec::new(),

        id,
        checkout_name: (!description.audit).then(|| crate::lean::tasks::checkout_slug(agent.title)),
        title: agent.title.to_owned(),
        summary: Some(description.summary.to_owned()),
        goal: gate_goal(description.focus, description.audit),
        section: Some("Quality Gates".to_owned()),

        depends_on,
        kind: agent.kind,

        reviewer: ReviewerSpec {
            summary: Some(description.reviewer_summary.to_owned()),
        },
    }
}

fn gate_goal(focus: &str, audit: bool) -> String {
    if audit {
        format!(prompts::template!(AUDIT_GATE_GOAL), focus = focus)
    } else {
        format!(prompts::template!(QUALITY_GATE_GOAL), focus = focus)
    }
}
