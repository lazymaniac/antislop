use super::super::*;

/// The edges between the session's own agents and the messages; the
/// layout of the units already added the dependencies and the arrows
/// inside each frame.
pub(super) fn add_edges(view: &View, graph: &mut Graph, extra_agents: &[&str]) {
    add_role_edges(graph, extra_agents);
    add_mail_edges(view, graph);
    // Internal endpoints stay in the view's links for stage inspection. External
    // edges attach to the containing work cards, preserving the existing routing.
    for edge in &mut graph.edges {
        edge.from = graph.work.card_key(&edge.from);
        edge.to = graph.work.card_key(&edge.to);
    }
    graph.edges.retain(|edge| edge.from != edge.to);
    // Resolve long report routes once per layout, rather than checking
    // every card again on each animation frame.
    let nodes = graph.nodes_by_key();
    let routes: Vec<_> = graph
        .edges
        .iter()
        .map(|edge| {
            graph
                .edge_path(edge, &nodes)
                .map(std::borrow::Cow::into_owned)
        })
        .collect();
    for (edge, path) in graph.edges.iter_mut().zip(routes) {
        edge.path = path;
    }
}

fn add_role_edges(graph: &mut Graph, extra_agents: &[&str]) {
    push_edge(
        graph,
        PLAN_REVIEWER.into(),
        ORCHESTRATOR.into(),
        Kind::Reviews,
        Some("R".into()),
    );
    push_edge(
        graph,
        AUDITOR.into(),
        ORCHESTRATOR.into(),
        Kind::Reviews,
        Some("R".into()),
    );
    for &key in extra_agents {
        push_edge(
            graph,
            ORCHESTRATOR.into(),
            key.into(),
            Kind::Supervises,
            None,
        );
    }
}

fn add_mail_edges(view: &View, graph: &mut Graph) {
    for ((from, to), (count, recent)) in aggregate_mail(view, &graph.work) {
        push_edge(
            graph,
            from,
            to,
            Kind::Mail { recent },
            Some(format!("M✉{count}")),
        );
    }
}

fn aggregate_mail(
    view: &View,
    work: &crate::lean::tui::work_units::WorkUnits,
) -> std::collections::BTreeMap<(String, String), (u32, bool)> {
    let mut links = std::collections::BTreeMap::new();
    for ((from, to), link) in &view.links {
        let pair = (work.card_key(from), work.card_key(to));
        if pair.0 == pair.1 {
            continue;
        }
        let (count, recent) = links.entry(pair).or_insert((0u32, false));
        *count = count.saturating_add(link.count);
        *recent |= link.last.elapsed() < RECENT;
    }
    links
}

fn push_edge(graph: &mut Graph, from: String, to: String, kind: Kind, label: Option<String>) {
    if from == to {
        return;
    }
    graph.edges.push(Edge {
        from,
        to,
        kind,
        label,
        path: None,
    });
}
