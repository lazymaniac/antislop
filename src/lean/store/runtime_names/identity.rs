/// Checkout identities sharing the `checkout` namespace (both `worktrees/`
/// directories and `antislop/` branches).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::lean) enum CheckoutIdentity {
    /// Writer checkout shared by all turns of a task.
    Task { plan: String, task: String },
    /// Old per-generation writer checkout named `<task id>-gN`.
    Writer { task: String, generation: i64 },
    /// Scratch checkout for a plan base.
    Base { plan: String, spec: String },
    /// Scratch checkout for resuming a task generation.
    Resume { task: String, generation: i64 },
    /// Review and observation views.
    View {
        task: String,
        kind: String,
        generation: i64,
        round: u32,
    },
}

impl CheckoutIdentity {
    pub(in crate::lean) fn task(plan: &str, task: &str) -> String {
        encode(&["task", plan, task])
    }

    pub(in crate::lean) fn writer(task: &str, generation: i64) -> String {
        encode(&["writer", task, &generation.to_string()])
    }

    pub(in crate::lean) fn base(plan: &str, spec: &str) -> String {
        encode(&["base", plan, spec])
    }

    pub(in crate::lean) fn resume(task: &str, generation: i64) -> String {
        encode(&["resume", task, &generation.to_string()])
    }

    pub(in crate::lean) fn view(task: &str, kind: &str, generation: i64, round: u32) -> String {
        let generation = generation.to_string();
        encode(&["view", task, kind, &generation, &round.to_string()])
    }

    /// The plan or else the task whose session the checkout belongs to.
    pub(in crate::lean) fn plan_or_task(&self) -> (Option<&str>, Option<&str>) {
        match self {
            Self::Task { plan, .. } | Self::Base { plan, .. } => (Some(plan), None),
            Self::Writer { task, .. } | Self::Resume { task, .. } | Self::View { task, .. } => {
                (None, Some(task))
            }
        }
    }

    pub(in crate::lean) fn decode(encoded: &str) -> Option<Self> {
        let parts = decode(encoded)?;
        Some(match parts.as_slice() {
            ["task", plan, task] => Self::Task {
                plan: (*plan).to_owned(),
                task: (*task).to_owned(),
            },
            ["writer", task, generation] => Self::Writer {
                task: (*task).to_owned(),
                generation: generation.parse().ok()?,
            },
            ["base", plan, spec] => Self::Base {
                plan: (*plan).to_owned(),
                spec: (*spec).to_owned(),
            },
            ["resume", task, generation] => Self::Resume {
                task: (*task).to_owned(),
                generation: generation.parse().ok()?,
            },
            ["view", task, kind, generation, round] => Self::View {
                task: (*task).to_owned(),
                kind: (*kind).to_owned(),
                generation: generation.parse().ok()?,
                round: round.parse().ok()?,
            },
            _ => return None,
        })
    }
}

/// Length-framed identity encoding so parts containing separators (`:`) or
/// digits can never collide.
fn encode(parts: &[&str]) -> String {
    let framed: Vec<_> = parts
        .iter()
        .map(|part| format!("{}:{part}", part.len()))
        .collect();
    framed.join(":")
}

fn decode(mut encoded: &str) -> Option<Vec<&str>> {
    let mut parts = Vec::new();
    loop {
        let (length, rest) = encoded.split_once(':')?;
        let (part, tail) = rest.split_at_checked(length.parse().ok()?)?;
        parts.push(part);
        if tail.is_empty() {
            return Some(parts);
        }
        encoded = tail.strip_prefix(':')?;
    }
}
