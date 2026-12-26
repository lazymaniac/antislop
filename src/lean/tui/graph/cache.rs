use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutIdentity {
    pub generation: u64,
    pub expanded: Option<String>,
    pub tab: usize,
    pub step: u8,
}

#[derive(Default)]
pub struct LayoutCache {
    pub(super) entry: Option<CachedGraph>,
}

pub(super) struct CachedGraph {
    generation: u64,
    revision: u64,
    counts: (usize, usize, usize),
    idle: bool,
    viewport: Option<(u16, u16)>,
    expanded: Option<String>,
    expanded_tab: usize,
    step: u8,
    pub(super) expires: Option<std::time::Instant>,
    graph: std::rc::Rc<Graph>,
}

struct CacheRequest<'a> {
    view: &'a View,
    generation: u64,
    scope: &'a Scope,
    collapsed: &'a std::collections::HashSet<String>,
    grouping: GroupingMode,
    viewport: Option<(u16, u16)>,
    expanded: Option<String>,
    expanded_tab: usize,
    step: u8,
}

impl LayoutCache {
    pub fn get(
        &mut self,
        view: &View,
        generation: u64,
        scope: &Scope,
        collapsed: &std::collections::HashSet<String>,
        grouping: GroupingMode,
        viewport: Option<(u16, u16)>,
    ) -> std::rc::Rc<Graph> {
        self.get_with_expanded(
            view,
            scope,
            collapsed,
            grouping,
            viewport,
            LayoutIdentity {
                generation,
                expanded: None,
                tab: 0,
                step: super::FULL_STEP,
            },
        )
    }

    pub fn get_with_expanded(
        &mut self,
        view: &View,
        scope: &Scope,
        collapsed: &std::collections::HashSet<String>,
        grouping: GroupingMode,
        viewport: Option<(u16, u16)>,
        identity: LayoutIdentity,
    ) -> std::rc::Rc<Graph> {
        let generation = identity.generation;
        let expanded = identity.expanded;
        let expanded_tab = identity.tab;
        let step = identity.step;
        let request = CacheRequest {
            view,
            generation,
            scope,
            collapsed,
            grouping,
            viewport,
            expanded,
            expanded_tab,
            step,
        };
        let now = std::time::Instant::now();
        if self.matches(&request, now) {
            return std::rc::Rc::clone(&self.entry.as_ref().expect("matched cache entry").graph);
        }
        self.rebuild(request, now)
    }

    fn matches(&self, request: &CacheRequest<'_>, now: std::time::Instant) -> bool {
        self.entry.as_ref().is_some_and(|entry| {
            let view = request.view;
            entry.generation == request.generation
                && entry.revision == view.layout_revision
                && entry.counts == counts(view)
                && entry.idle == view.idle
                && entry.viewport == request.viewport
                && entry.expanded == request.expanded
                && entry.expanded_tab == request.expanded_tab
                && entry.step == request.step
                && &entry.graph.scope == request.scope
                && &entry.graph.collapsed == request.collapsed
                && entry.graph.grouping == request.grouping
                && entry.expires.is_none_or(|expiry| now < expiry)
        })
    }

    fn rebuild(
        &mut self,
        request: CacheRequest<'_>,
        now: std::time::Instant,
    ) -> std::rc::Rc<Graph> {
        #[cfg(test)]
        crate::lean::tui::GRAPH_LAYOUT_REBUILDS.with(|counts| {
            let cache = self as *const Self as usize;
            *counts.borrow_mut().entry(cache).or_default() += 1;
        });
        let view = request.view;
        let graph = std::rc::Rc::new(Graph::new_animated(
            view,
            request.scope,
            request.collapsed,
            request.grouping,
            request.viewport,
            (request.expanded.clone(), request.expanded_tab),
            request.step,
        ));
        // A room closes once the moment that kept it open is over.
        let moment = view.moment_ends_in().filter(|_| request.scope.office);
        let expires = view
            .links
            .values()
            .filter_map(|link| link.last.checked_add(RECENT))
            .chain(moment.and_then(|left| now.checked_add(left)))
            .filter(|expiry| *expiry > now)
            .min();
        self.entry = Some(CachedGraph {
            generation: request.generation,
            revision: view.layout_revision,
            counts: counts(view),
            idle: view.idle,
            viewport: request.viewport,
            expanded: request.expanded,
            expanded_tab: request.expanded_tab,
            step: request.step,
            expires,
            graph: std::rc::Rc::clone(&graph),
        });
        graph
    }
}

fn counts(view: &View) -> (usize, usize, usize) {
    (view.tasks.len(), view.agents.len(), view.links.len())
}
