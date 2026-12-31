use super::*;

pub fn work_kind_name(kind: WorkKind) -> &'static str {
    match kind {
        WorkKind::Orchestration => "orchestration",
        WorkKind::Options => "options",
        WorkKind::Planning => "planning",
        WorkKind::Architecture => "architecture",
        WorkKind::Implementation => "implementation",
        WorkKind::CodeQuality => "code_quality",
        WorkKind::Testing => "testing",
        WorkKind::SecurityPerformance => "security_performance",
        WorkKind::Research => "research",
        WorkKind::Writing => "writing",
        WorkKind::Analysis => "analysis",
        WorkKind::Delivery => "delivery",
        WorkKind::UiDesign => "ui_design",
        WorkKind::Custom => "custom",
    }
}

/// The kind of work that an agent does, from its name in the settings.
pub(crate) fn kind_of_agent(name: &str) -> WorkKind {
    let mut shipped = WorkKind::ALL.into_iter();
    shipped
        .find(|kind| work_kind_name(*kind) == name)
        .unwrap_or(WorkKind::Custom)
}

/// Whether task `from` depends directly or transitively on `target`.
pub fn depends_transitively(tasks: &[TaskContract], from: &str, target: &str) -> bool {
    dependencies_of(tasks, from).contains(target)
}

pub(super) fn dependencies_of<'a>(tasks: &'a [TaskContract], from: &str) -> BTreeSet<&'a str> {
    // Match the first contract even when validating a malformed plan with duplicate IDs.
    let index: HashMap<_, _> = tasks
        .iter()
        .rev()
        .map(|t| (t.id.as_str(), &t.depends_on))
        .collect();
    let parents = |id: &str| {
        index
            .get(id)
            .into_iter()
            .flat_map(|deps| deps.iter().map(String::as_str))
    };
    reachable(parents(from), parents)
}

/// Follow edges from all starting IDs, including the starts and any missing endpoints.
pub(in crate::lean) fn reachable<'a, I: IntoIterator<Item = &'a str>>(
    starts: impl IntoIterator<Item = &'a str>,
    neighbors: impl Fn(&str) -> I,
) -> BTreeSet<&'a str> {
    let mut seen = BTreeSet::new();
    let mut pending: Vec<_> = starts.into_iter().collect();
    while let Some(id) = pending.pop() {
        if seen.insert(id) {
            pending.extend(neighbors(id));
        }
    }
    seen
}

/// What the parallelism rule reads of a task, so the core's specs and a
/// frontend's rows share one implementation of it.
pub struct PeerNode<'a> {
    pub id: &'a str,
    pub depends_on: &'a [String],
}

impl<'a> From<&'a TaskContract> for PeerNode<'a> {
    fn from(task: &'a TaskContract) -> Self {
        Self {
            id: &task.id,
            depends_on: &task.depends_on,
        }
    }
}

/// Reverse edges in plan order. A search follows even a finished task unless
/// the caller excluded it when building the index.
pub(in crate::lean) struct Dependents<'a>(HashMap<&'a str, Vec<&'a str>>);

impl<'a> Dependents<'a> {
    pub fn new(nodes: impl Iterator<Item = PeerNode<'a>>) -> Self {
        let mut children = HashMap::<_, Vec<_>>::new();
        for node in nodes {
            for parent in node.depends_on {
                children.entry(parent.as_str()).or_default().push(node.id);
            }
        }
        Self(children)
    }

    pub fn children_of(&self, id: &str) -> &[&'a str] {
        self.0.get(id).map_or(&[], Vec::as_slice)
    }

    /// The start is included only when a dependency cycle leads back to it.
    pub fn all(&self, id: &str) -> BTreeSet<&'a str> {
        reachable(self.children_of(id).iter().copied(), |id| {
            self.children_of(id).iter().copied()
        })
    }
}

/// For each task id, lists the peer task ids with which it can execute in parallel
/// (neither depends on the other; writers use isolated worktrees).
pub fn parallel_peers(tasks: &[TaskContract]) -> HashMap<String, Vec<String>> {
    let nodes: Vec<_> = tasks.iter().map(PeerNode::from).collect();
    peers_of(&nodes)
}

/// [`parallel_peers`] over plain nodes. Each task's dependency chain is walked
/// once, so the cost is the plan's own size (tasks x edges), not a walk per pair.
pub fn peers_of(nodes: &[PeerNode]) -> HashMap<String, Vec<String>> {
    let index = peer_index(nodes);
    let reaches = dependency_reachability(nodes, &index);
    nodes
        .iter()
        .enumerate()
        .map(|(at, task)| (task.id.to_owned(), peer_ids(at, task, nodes, &reaches)))
        .collect()
}

fn peer_index<'a>(nodes: &[PeerNode<'a>]) -> HashMap<&'a str, usize> {
    nodes
        .iter()
        .enumerate()
        .map(|(at, node)| (node.id, at))
        .collect()
}

fn dependency_reachability(nodes: &[PeerNode], index: &HashMap<&str, usize>) -> Vec<Vec<bool>> {
    (0..nodes.len())
        .map(|from| reachable_nodes(from, nodes, index))
        .collect()
}

fn reachable_nodes(from: usize, nodes: &[PeerNode], index: &HashMap<&str, usize>) -> Vec<bool> {
    let mut seen = vec![false; nodes.len()];
    let mut stack = vec![from];
    while let Some(at) = stack.pop() {
        for dependency in nodes[at].depends_on {
            if let Some(&to) = index.get(dependency.as_str())
                && !std::mem::replace(&mut seen[to], true)
            {
                stack.push(to);
            }
        }
    }
    seen
}

fn peer_ids(at: usize, task: &PeerNode, nodes: &[PeerNode], reaches: &[Vec<bool>]) -> Vec<String> {
    nodes
        .iter()
        .enumerate()
        .filter(|&(other_at, other)| peers_can_run(at, task, other_at, other, reaches))
        .map(|(_, other)| other.id.to_owned())
        .collect()
}

fn peers_can_run(
    at: usize,
    task: &PeerNode,
    other_at: usize,
    other: &PeerNode,
    reaches: &[Vec<bool>],
) -> bool {
    other_at != at && other.id != task.id && !reaches[at][other_at] && !reaches[other_at][at]
}

/// Builds a structured Markdown plan document with sections assigned to tasks.
/// If the orchestrator's text already contains Markdown headings or paragraphs,
/// preserves them and appends structured section blocks for any tasks not yet
/// covered by a `#` heading so every task is mapped to a document section.
pub fn render_plan_document(markdown: &str, tasks: &[TaskContract]) -> String {
    let peers = parallel_peers(tasks);
    let trimmed = markdown.trim();
    let mut document = plan_document_start(trimmed);
    for (index, task) in tasks.iter().enumerate() {
        append_plan_task(&mut document, trimmed, index, task, &peers);
        if !task.acceptance_criteria.is_empty() {
            document.push_str(&format!("\nAcceptance criteria for `{}`:\n", task.id));
            for criterion in &task.acceptance_criteria {
                document.push_str(&format!("- **{}**: {}\n", criterion.id, criterion.text));
            }
            document.push('\n');
        }
    }
    document.trim_end().to_owned()
}

fn plan_document_start(markdown: &str) -> String {
    let mut document = if markdown.is_empty() {
        "# Execution Plan\n\n".to_owned()
    } else {
        format!("{markdown}\n\n")
    };
    if !has_section_headers(markdown) {
        document.push_str("## Plan Sections & Task Breakdown\n\n");
    }
    document
}

fn has_section_headers(markdown: &str) -> bool {
    markdown
        .lines()
        .any(|line| line.trim_start().starts_with('#'))
}

fn append_plan_task(
    document: &mut String,
    markdown: &str,
    index: usize,
    task: &TaskContract,
    peers: &HashMap<String, Vec<String>>,
) {
    if markdown.contains(&format!("[{}]", task.id)) {
        return;
    }
    append_task_heading(document, index, task);
    append_task_details(document, task);
    append_task_relationships(document, task, peers);
}

fn append_task_heading(document: &mut String, index: usize, task: &TaskContract) {
    let section = task
        .section
        .as_deref()
        .filter(|section| !section.trim().is_empty())
        .unwrap_or(&task.title);
    document.push_str(&format!("### {}. {} [{}]\n", index + 1, section, task.id));
}

fn append_task_details(document: &mut String, task: &TaskContract) {
    document.push_str(&format!("- **Task**: `{}` — {}\n", task.id, task.title));
    document.push_str(&format!("- **Kind**: `{}`", work_kind_name(task.kind)));
    document.push_str(if task.change_kind.has_delivery() {
        " (file changes)\n"
    } else {
        " (report)\n"
    });
    document.push_str(&format!("- **Goal**: {}\n", task.goal));
}

fn append_task_relationships(
    document: &mut String,
    task: &TaskContract,
    peers: &HashMap<String, Vec<String>>,
) {
    let dependencies = dependency_text(task);
    let parallel = peer_text(task, peers);
    document.push_str(&format!("- **Depends on**: {dependencies}\n"));
    document.push_str(&format!("- **Parallel with**: {parallel}\n\n"));
}

fn dependency_text(task: &TaskContract) -> String {
    if task.depends_on.is_empty() {
        "none (can start immediately)".into()
    } else {
        task.depends_on.join(", ")
    }
}

fn peer_text(task: &TaskContract, peers: &HashMap<String, Vec<String>>) -> String {
    peers
        .get(&task.id)
        .filter(|peers| !peers.is_empty())
        .map(|peers| peers.join(", "))
        .unwrap_or_else(|| "sequential".to_owned())
}
