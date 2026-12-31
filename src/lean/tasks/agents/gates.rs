//! The checks of the finished change, which the runtime adds to a plan.

use super::*;
use crate::config::{OwnAgent, OwnAgents};
use crate::lean::prompts;
use std::borrow::Cow;

/// Begins the id of the gate of an agent that the user added.
const OWN_GATE: &str = "agent-";

/// A task that checks what the writers of a plan built together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gate<'a> {
    pub id: Cow<'a, str>,
    pub kind: WorkKind,
    /// The agent of the user's own that does it.
    own_agent: Option<&'a str>,
    pub title: &'a str,
    pub focus: &'a str,
    summary: &'a str,
    reviewer_summary: &'a str,
    changes_code: bool,
    /// Whether it changes code that the other gates have to see.
    comes_first: bool,
}

/// In the order they run: the clean-up can change code that the tests and the
/// audit examine side by side afterwards.
pub const GATES: [Gate<'static>; 3] = [
    Gate {
        id: Cow::Borrowed("code-quality"),
        kind: WorkKind::CodeQuality,
        own_agent: None,
        changes_code: true,
        comes_first: true,
        title: prompts::CODE_QUALITY_TITLE,
        focus: prompts::CODE_QUALITY_FOCUS,
        summary: prompts::CODE_QUALITY_GATE_SUMMARY,
        reviewer_summary: prompts::CODE_QUALITY_REVIEW_SUMMARY,
    },
    Gate {
        id: Cow::Borrowed("review-testing"),
        kind: WorkKind::Testing,
        own_agent: None,
        changes_code: true,
        comes_first: false,
        title: prompts::REVIEW_TESTING_TITLE,
        focus: prompts::REVIEW_TESTING_FOCUS,
        summary: prompts::TESTING_GATE_SUMMARY,
        reviewer_summary: prompts::TESTING_REVIEW_SUMMARY,
    },
    Gate {
        id: Cow::Borrowed("security-performance-audit"),
        kind: WorkKind::SecurityPerformance,
        own_agent: None,
        changes_code: false,
        comes_first: false,
        title: prompts::SECURITY_PERFORMANCE_AUDIT_TITLE,
        focus: prompts::SECURITY_PERFORMANCE_AUDIT_FOCUS,
        summary: prompts::SECURITY_PERFORMANCE_GATE_SUMMARY,
        reviewer_summary: prompts::AUDIT_REVIEW_SUMMARY,
    },
];

/// The quality gate when only static checks are chosen. These change no code,
/// so nothing has to wait for them.
fn static_checks(quality: Gate<'static>) -> Gate<'static> {
    Gate {
        comes_first: false,
        focus: prompts::STATIC_CHECKS_FOCUS,
        summary: prompts::STATIC_CHECKS_SUMMARY,
        reviewer_summary: prompts::STATIC_CHECKS_REVIEW_SUMMARY,
        ..quality
    }
}

fn own_gate<'a>(name: &'a str, agent: &'a OwnAgent) -> Gate<'a> {
    Gate {
        id: own_gate_id(name).into(),
        kind: WorkKind::Custom,
        own_agent: Some(name),
        title: name,
        focus: agent.task.trim_end_matches('.'),
        summary: &agent.task,
        reviewer_summary: prompts::OWN_AGENT_REVIEW_SUMMARY,
        changes_code: agent.changes_code,
        comes_first: agent.changes_code,
    }
}

fn own_gate_id(name: &str) -> String {
    format!("{OWN_GATE}{}", checkout_slug(name))
}

/// Whether a plan can wait for `id` although none of its tasks has that id.
pub(in crate::lean::tasks) fn is_gate_id(id: &str) -> bool {
    id.starts_with(OWN_GATE) || GATES.iter().any(|gate| gate.id == id)
}

/// How the planner calls the gates of the chosen agents.
pub(in crate::lean::tasks) fn gate_ids(agents: &AgentSet) -> impl Iterator<Item = String> {
    let shipped = GATES.into_iter().filter(|gate| agents.includes(gate.kind));
    let own = agents.iter().filter_map(|agent| match agent {
        OptionalAgent::Own(name) => Some(own_gate_id(name)),
        _ => None,
    });
    shipped.map(|gate| gate.id.into_owned()).chain(own)
}

/// The gates of the chosen agents in the order they run.
fn chosen<'a>(agents: &AgentSet, own: &'a OwnAgents) -> Vec<Gate<'a>> {
    let light = agents.has(&OptionalAgent::StaticChecks);
    let shipped = GATES.into_iter().filter(|gate| agents.includes(gate.kind));
    let shipped = shipped.map(|gate| match gate.kind {
        WorkKind::CodeQuality if light => static_checks(gate),
        _ => gate,
    });
    let own = own.iter().filter(|(name, _)| {
        let agent = OptionalAgent::Own((*name).clone());
        agents.has(&agent)
    });
    let own = own.map(|(name, agent)| own_gate(name, agent));
    let mut gates: Vec<_> = shipped.chain(own).collect();
    gates.sort_by_key(|gate| !gate.comes_first);
    gates
}

/// The plan with the chosen gates after all of its writers, in place of the
/// gates it had. A task that waited for a gate which is no longer there waits
/// for the remaining ones, or for the writers when none remains.
pub fn with_gates(
    mut tasks: Vec<TaskContract>,
    agents: &AgentSet,
    own: &OwnAgents,
) -> Vec<TaskContract> {
    let former: Vec<_> = tasks.extract_if(.., |task| task.quality_gate).collect();
    let writers = writer_ids(&tasks);
    if !writers.is_empty() {
        let gates = generate(&tasks, &writers, chosen(agents, own));
        let agent_of = |id: &str| {
            let removed = former.iter().find(|gate| gate.id == id);
            let removed = removed.map(|gate| gate.agent().to_owned());
            removed.or_else(|| agent_of_gate(id, own))
        };
        retarget_checkpoints(&mut tasks, agent_of, &gates, &writers);
        tasks.extend(gates);
    }
    let tasks = refresh_existing_options(tasks);
    // An invalid graph stays as it is, for validation to name the cause.
    super::plan::order_graph(tasks.clone()).unwrap_or(tasks)
}

/// Whose gate usually has this id.
fn agent_of_gate(id: &str, own: &OwnAgents) -> Option<String> {
    let shipped = GATES.into_iter().find(|gate| gate.id == id);
    let shipped = shipped.map(|gate| work_kind_name(gate.kind).to_owned());
    shipped.or_else(|| own.keys().find(|name| own_gate_id(name) == id).cloned())
}

fn generate(
    tasks: &[TaskContract],
    writers: &[String],
    chosen: Vec<Gate<'_>>,
) -> Vec<TaskContract> {
    let mut ids = tasks.iter().map(|task| task.id.clone()).collect();
    let deferred = tasks
        .iter()
        .any(|task| task.changes_code() && task.deferred);
    let mut dependencies = writers.to_vec();
    let mut gates = Vec::new();
    for gate in chosen {
        let id = reserve_task_id(&gate.id, &mut ids);
        let mut task = gate_task(&gate, id.clone(), dependencies.clone());
        task.deferred = deferred;
        gates.push(task);
        if gate.comes_first {
            dependencies.push(id);
        }
    }
    gates
}

/// Points tasks that wait for a gate at the gates of `current`, whose ids can
/// differ from the usual ones when an authored task already has such an id.
fn retarget_checkpoints(
    tasks: &mut [TaskContract],
    agent_of: impl Fn(&str) -> Option<String>,
    current: &[TaskContract],
    writers: &[String],
) {
    let authored: BTreeSet<_> = tasks.iter().map(|task| task.id.clone()).collect();
    let every_gate: Vec<_> = current.iter().map(|gate| gate.id.clone()).collect();
    let remaining = if every_gate.is_empty() {
        writers
    } else {
        &every_gate
    };
    for task in tasks {
        let mut dependencies: Vec<String> = Vec::new();
        for id in &task.depends_on {
            let same = |agent: String| current.iter().find(|gate| gate.agent() == agent);
            let targets = match agent_of(id).filter(|_| !authored.contains(id)) {
                None => std::slice::from_ref(id),
                Some(agent) => same(agent).map_or(remaining, |gate| std::slice::from_ref(&gate.id)),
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

fn gate_task(gate: &Gate<'_>, id: String, depends_on: Vec<String>) -> TaskContract {
    TaskContract {
        change_kind: if gate.changes_code {
            ChangeKind::Code
        } else {
            ChangeKind::None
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
        checkout_name: gate.changes_code.then(|| checkout_slug(gate.title)),
        title: gate.title.to_owned(),
        summary: Some(gate.summary.to_owned()),
        goal: gate_goal(gate),
        section: Some("Quality Gates".to_owned()),

        depends_on,
        kind: gate.kind,
        own_agent: gate.own_agent.map(str::to_owned),

        reviewer: ReviewerSpec {
            summary: Some(gate.reviewer_summary.to_owned()),
        },
    }
}

fn gate_goal(gate: &Gate<'_>) -> String {
    if gate.changes_code {
        format!(prompts::template!(QUALITY_GATE_GOAL), focus = gate.focus)
    } else {
        format!(prompts::template!(AUDIT_GATE_GOAL), focus = gate.focus)
    }
}
