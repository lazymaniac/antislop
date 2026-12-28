use super::super::*;
use super::{edges, units};
use crate::lean::tui::work_units::listed_order;

pub(super) struct Builder<'a> {
    pub(super) view: &'a View,
    pub(super) graph: Graph,
    pub(super) size: Size,
    pub(super) index: HashMap<&'a str, usize>,
    pub(super) admin: Vec<(&'a str, bool)>,
    pub(super) extra_agents: Vec<&'a str>,
    pub(super) viewport: Option<(u16, u16)>,
    /// How far the expanded card has grown, of `FULL_STEP`.
    pub(super) step: u8,
    /// Columns kept clear on either side of the rows for the lanes.
    pub(super) lanes: u16,
    /// The cards of the office whose rooms may be closed, and whether
    /// nothing goes on there.
    resting: HashMap<String, bool>,
    /// The card in focus, whose room is open in any case.
    focus: Option<String>,
}

impl<'a> Builder<'a> {
    pub(super) fn new(
        view: &'a View,
        scope: &Scope,
        collapsed: &std::collections::HashSet<String>,
        grouping: GroupingMode,
        viewport: Option<(u16, u16)>,
        expanded: Option<String>,
        step: u8,
    ) -> Self {
        let mut graph = empty_graph(scope, collapsed, grouping);
        graph.work = super::super::super::work_units::WorkUnits::new(view);
        let expanded = expanded.map(|key| graph.work.card_key(&key));
        graph.office = scope.office && office::fits(viewport);
        let size = Size::fit(viewport, expanded, graph.office).animated(step);
        let index = task_index(view);
        let extra_agents = extra_agents(view, &graph.work);
        let admin = admin_agents(view, &extra_agents, &graph);
        let units = graph.work.units.iter().filter(|_| graph.office);
        let resting = units
            .filter_map(|unit| Some((unit.card.clone(), office::rests(view, unit)?)))
            .collect();
        let focus = scope.focus.as_deref().map(|key| graph.work.card_key(key));
        Self {
            view,
            graph,
            size,
            index,
            admin,
            extra_agents,
            viewport,
            step,
            lanes: 0,
            resting,
            focus,
        }
    }

    /// Whether the room of `card` is closed: nothing goes on in it, or the
    /// user `toggled` it. One that rests opens for whoever looks at it.
    pub(super) fn is_closed(&self, card: &str, toggled: bool) -> bool {
        match self.resting.get(card) {
            Some(true) => !toggled && self.focus.as_deref() != Some(card),
            Some(false) => toggled,
            None => false,
        }
    }

    pub(super) fn build(mut self) -> Graph {
        units::place(&mut self);
        edges::add_edges(self.view, &mut self.graph, &self.extra_agents);
        set_graph_bounds(&mut self.graph);
        self.graph
    }

    pub(super) fn matches_query(&self, key: &str) -> bool {
        unit_matches(self.view, &self.graph, key)
    }
}

fn empty_graph(
    scope: &Scope,
    collapsed: &std::collections::HashSet<String>,
    grouping: GroupingMode,
) -> Graph {
    Graph {
        work: Default::default(),
        nodes: Vec::new(),
        frames: Vec::new(),
        edges: Vec::new(),
        width: 0,
        height: 0,
        scope: scope.clone(),
        collapsed: collapsed.clone(),
        grouping,
        expanded: None,
        expanded_tab: 0,
        office: false,
        building: Default::default(),
    }
}

fn task_index(view: &View) -> HashMap<&str, usize> {
    view.tasks
        .iter()
        .enumerate()
        .map(|(index, task)| (task.id.as_str(), index))
        .collect()
}

/// The agents with a card of their own, which nobody has who works on a task.
fn extra_agents<'a>(
    view: &'a View,
    work: &crate::lean::tui::work_units::WorkUnits,
) -> Vec<&'a str> {
    let mut agents: Vec<_> = view
        .current_agents()
        .map(String::as_str)
        .filter(|key| {
            work.card_key(key) == *key
                && !matches!(
                    *key,
                    PLAN_REVIEWER | ORCHESTRATOR | AUDITOR | crate::lean::PLANNER
                )
                && crate::lean::task_role(key).is_none()
        })
        .collect();
    agents.sort_by_key(|key| listed_order(key));
    agents
}

fn admin_agents<'a>(view: &View, extra: &[&'a str], builder: &Graph) -> Vec<(&'a str, bool)> {
    let mut agents = vec![(ORCHESTRATOR, unit_matches(view, builder, ORCHESTRATOR))];
    for key in [crate::lean::PLANNER, AUDITOR] {
        if builder.work.for_stage(key).is_some() {
            agents.push((key, unit_matches(view, builder, key)));
        }
    }
    for key in extra {
        if !agents.iter().any(|(known, _)| known == key) {
            agents.push((key, unit_matches(view, builder, key)));
        }
    }
    agents.sort_by_key(|(key, _)| (workflow_stage(key), listed_order(key)));
    agents
}

fn task_matches(view: &View, key: &str, query: &str) -> bool {
    let Some((_, id)) = key.split_once(':') else {
        return false;
    };
    let Some(task) = view.tasks.iter().find(|task| task.id == id) else {
        return false;
    };
    task_fields_match(task, query)
        || task
            .summary
            .as_ref()
            .is_some_and(|text| text.to_lowercase().contains(query))
        || task
            .reviewer_summary
            .as_ref()
            .is_some_and(|text| text.to_lowercase().contains(query))
        || task
            .effect
            .as_ref()
            .is_some_and(|text| text.to_lowercase().contains(query))
}

fn task_fields_match(task: &super::super::super::view::TaskRow, query: &str) -> bool {
    [
        task.title.to_lowercase(),
        task.status.to_lowercase(),
        taskinfo::worker_status(task).to_lowercase(),
        taskinfo::reviewer_status(task).to_lowercase(),
        task.goal.to_lowercase(),
        task.focus.to_lowercase(),
    ]
    .iter()
    .any(|text| text.contains(query))
}

/// Whether a card passes every part of the scope.
fn scope_matches(view: &View, scope: &Scope, key: &str) -> bool {
    scope.visibility_exception.as_deref() == Some(key)
        || (query_matches(view, scope.query.as_deref(), key)
            && (scope.states.is_empty() || scope.states.contains(&health(view, key)))
            && (scope.providers.is_empty()
                || super::super::health::providers_of(view, key)
                    .iter()
                    .any(|provider| scope.providers.contains(*provider))))
}

fn query_matches(view: &View, query: Option<&str>, key: &str) -> bool {
    let Some(query) = query.map(str::trim).filter(|query| !query.is_empty()) else {
        return true;
    };
    let query = query.to_lowercase();
    key.to_lowercase().contains(&query)
        || node_name(key).to_lowercase().contains(&query)
        || task_matches(view, key, &query)
}

/// The layout already set the width, the viewport's unless the rows need
/// more, and the height, which counts the lines of edges below the last
/// row.
fn set_graph_bounds(graph: &mut Graph) {
    let nodes = graph
        .nodes
        .iter()
        .filter(|node| node.visible)
        .map(|node| (node.right(), node.y.saturating_add(node.height)));
    let frames = graph
        .frames
        .iter()
        .filter(|frame| frame.visible)
        .map(|frame| (frame.x + frame.width, frame.y.saturating_add(frame.height)));
    let (right, bottom) = nodes.chain(frames).fold((0, 0), |(right, bottom), (r, b)| {
        (right.max(r), bottom.max(b))
    });
    graph.width = graph.width.max(right);
    // Keep the row below the final cards available for report links.
    graph.height = graph.height.max(bottom.saturating_add(1));
}

fn unit_matches(view: &View, graph: &Graph, key: &str) -> bool {
    graph.work.for_stage(key).map_or_else(
        || scope_matches(view, &graph.scope, key),
        |unit| {
            unit.stages
                .iter()
                .any(|stage| scope_matches(view, &graph.scope, &stage.id.0))
        },
    )
}
