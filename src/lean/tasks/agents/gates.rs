//! The checks of the finished change, which the runtime adds to a plan.

use super::*;
use crate::lean::prompts;

/// A task that checks what the writers of a plan built together.
#[derive(Debug, PartialEq, Eq)]
pub struct Gate {
    pub id: &'static str,
    pub kind: WorkKind,
    pub title: &'static str,
    pub focus: &'static str,
    summary: &'static str,
    reviewer_summary: &'static str,
}

/// In the order they run: the clean-up can change code that the tests and the
/// audit examine side by side afterwards.
pub const GATES: [Gate; 3] = [
    Gate {
        id: "code-quality",
        kind: WorkKind::CodeQuality,
        title: prompts::CODE_QUALITY_TITLE,
        focus: prompts::CODE_QUALITY_FOCUS,
        summary: prompts::CODE_QUALITY_GATE_SUMMARY,
        reviewer_summary: prompts::CODE_QUALITY_REVIEW_SUMMARY,
    },
    Gate {
        id: "review-testing",
        kind: WorkKind::Testing,
        title: prompts::REVIEW_TESTING_TITLE,
        focus: prompts::REVIEW_TESTING_FOCUS,
        summary: prompts::TESTING_GATE_SUMMARY,
        reviewer_summary: prompts::TESTING_REVIEW_SUMMARY,
    },
    Gate {
        id: "security-performance-audit",
        kind: WorkKind::SecurityPerformance,
        title: prompts::SECURITY_PERFORMANCE_AUDIT_TITLE,
        focus: prompts::SECURITY_PERFORMANCE_AUDIT_FOCUS,
        summary: prompts::SECURITY_PERFORMANCE_GATE_SUMMARY,
        reviewer_summary: prompts::AUDIT_REVIEW_SUMMARY,
    },
];

/// Takes the place of the first gate when only static checks are chosen.
const STATIC_CHECKS: Gate = Gate {
    focus: prompts::STATIC_CHECKS_FOCUS,
    summary: prompts::STATIC_CHECKS_SUMMARY,
    reviewer_summary: prompts::STATIC_CHECKS_REVIEW_SUMMARY,
    ..GATES[0]
};

/// The plan with the chosen gates after all of its writers, in place of the
/// gates it had. A task that waited for a gate which is no longer there waits
/// for the remaining ones, or for the writers when none remains.
pub fn with_gates(mut tasks: Vec<TaskContract>, agents: AgentSet) -> Vec<TaskContract> {
    let former: Vec<_> = tasks.extract_if(.., |task| task.quality_gate).collect();
    let writers = writer_ids(&tasks);
    if !writers.is_empty() {
        let gates = generate(&tasks, &writers, agents);
        retarget_checkpoints(&mut tasks, &former, &gates, &writers);
        tasks.extend(gates);
    }
    let tasks = refresh_existing_options(tasks);
    // An invalid graph stays as it is, for validation to name the cause.
    super::plan::order_graph(tasks.clone()).unwrap_or(tasks)
}

fn generate(tasks: &[TaskContract], writers: &[String], agents: AgentSet) -> Vec<TaskContract> {
    let mut ids = tasks.iter().map(|task| task.id.clone()).collect();
    let deferred = tasks
        .iter()
        .any(|task| task.changes_code() && task.deferred);
    let mut gates: Vec<TaskContract> = Vec::new();
    for gate in GATES.iter().filter(|gate| agents.includes(gate.kind)) {
        let light = gate.kind == WorkKind::CodeQuality && agents.has(OptionalAgent::StaticChecks);
        let gate = if light { &STATIC_CHECKS } else { gate };
        let mut dependencies = writers.to_vec();
        // Static checks change no code, so nothing has to wait for them.
        if agents.has(OptionalAgent::CodeQuality) {
            dependencies.extend(gates.first().map(|quality| quality.id.clone()));
        }
        let mut task = gate_task(gate, reserve_task_id(gate.id, &mut ids), dependencies);
        task.deferred = deferred;
        gates.push(task);
    }
    gates
}

/// Points tasks that wait for a gate at the gates of `current`, whose ids can
/// differ from the usual ones when an authored task already has such an id.
fn retarget_checkpoints(
    tasks: &mut [TaskContract],
    former: &[TaskContract],
    current: &[TaskContract],
    writers: &[String],
) {
    let authored: BTreeSet<_> = tasks.iter().map(|task| task.id.clone()).collect();
    let kind_of = |id: &String| {
        let known = GATES.iter().find(|gate| gate.id == id);
        let removed = former.iter().find(|gate| gate.id == *id);
        let kind = removed
            .map(|gate| gate.kind)
            .or(known.map(|gate| gate.kind));
        kind.filter(|_| !authored.contains(id))
    };
    let every_gate: Vec<_> = current.iter().map(|gate| gate.id.clone()).collect();
    let remaining = if every_gate.is_empty() {
        writers
    } else {
        &every_gate
    };
    for task in tasks {
        let mut dependencies: Vec<String> = Vec::new();
        for id in &task.depends_on {
            let same = |kind| current.iter().find(|gate| gate.kind == kind);
            let targets = match kind_of(id) {
                None => std::slice::from_ref(id),
                Some(kind) => same(kind).map_or(remaining, |gate| std::slice::from_ref(&gate.id)),
            };
            for target in targets {
                if !dependencies.contains(target) {
                    dependencies.push(target.clone());
                }
            }
        }
        task.depends_on = dependencies;
    }
}

fn writer_ids(tasks: &[TaskContract]) -> Vec<String> {
    let writers = tasks.iter().filter(|task| task.changes_code());
    writers.map(|task| task.id.clone()).collect()
}

fn gate_task(gate: &Gate, id: String, depends_on: Vec<String>) -> TaskContract {
    let audit = gate.kind == WorkKind::SecurityPerformance;
    TaskContract {
        change_kind: if audit {
            ChangeKind::None
        } else {
            ChangeKind::Code
        },
        outputs: Vec::new(),
        delivery: None,
        deferred: false,
        quality_gate: true,
        acceptance_criteria: Vec::new(),
        options_for: None,
        open_decisions: None,
        planning_inputs: Vec::new(),
        result_inputs: Vec::new(),

        id,
        checkout_name: (!audit).then(|| crate::lean::tasks::checkout_slug(gate.title)),
        title: gate.title.to_owned(),
        summary: Some(gate.summary.to_owned()),
        goal: gate_goal(gate.focus, audit),
        section: Some("Quality Gates".to_owned()),

        depends_on,
        kind: gate.kind,

        reviewer: ReviewerSpec {
            summary: Some(gate.reviewer_summary.to_owned()),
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
