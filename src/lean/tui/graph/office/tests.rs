use super::*;
use crate::lean::tui::view::Agent;
use serde_json::json;

mod building;
mod closed;
mod pictures;
mod queue;
mod review;
mod screen;
mod stories;

fn office() -> Theme {
    Theme::new(true, false).with_office(true)
}

/// A team at work: one task done, one in progress, one in review, one that
/// waits for them, one that failed.
fn team() -> View {
    let mut view = View::default();
    let task = |id: &str, title: &str, kind: &str, deps: &[&str]| {
        json!({"id": id, "title": title, "goal": title, "kind": kind,
            "depends_on": deps, "change_kind": "code"})
    };
    view.apply(
        &json!({"seq": 1, "kind": "plan_proposed", "plan_id": "p", "payload": {
        "tasks": [
            task("map", "Map the module", "research", &[]),
            task("office", "Draw the office", "implementation", &["map"]),
            task("checks", "Test the kitchen", "testing", &["map"]),
            task("docs", "Describe the look", "writing", &["office", "checks"]),
        ]}}),
    );
    view.plan = Some("p".into());
    for (id, status, round) in [
        ("map", "approved", 1),
        ("office", "working", 2),
        ("checks", "failed", 1),
        ("docs", "queued", 0),
    ] {
        let task = view.tasks.iter_mut().find(|task| task.id == id).unwrap();
        task.status = status.into();
        task.round = round;
    }
    let mut agent = |key: &str, running: bool, activity: &str| {
        view.agents.insert(
            key.into(),
            Agent {
                running,
                activity: activity.into(),
                turns: 1,
                provider: "claude".into(),
                model: Some("opus".into()),
                ..Agent::default()
            },
        );
    };
    agent(ORCHESTRATOR, true, "starting turn");
    agent(crate::lean::PLANNER, false, "plan accepted");
    agent("worker:office", true, "starting turn");
    view.doing.insert("worker:office".into(), Doing::Editing);
    view
}

fn graph(view: &View, viewport: (u16, u16)) -> Graph {
    focused(view, viewport, ORCHESTRATOR)
}

fn focused(view: &View, viewport: (u16, u16), selected: &str) -> Graph {
    let scope = Scope {
        office: true,
        focus: Some(selected.to_owned()),
        ..Scope::default()
    };
    Graph::new_with_viewport(
        view,
        &scope,
        &Default::default(),
        GroupingMode::Dependency,
        Some(viewport),
    )
}

fn paint(view: &View, viewport: (u16, u16), selected: &str, tick: u64) -> Canvas {
    let graph = focused(view, viewport, selected);
    let mut canvas = Canvas::new_window(0, 0, viewport.0, viewport.1.max(graph.height));
    graph.render_with(
        view,
        &mut canvas,
        Relations::default(),
        selected,
        &office(),
        tick,
    );
    canvas
}

fn text(view: &View, viewport: (u16, u16), tick: u64) -> String {
    paint(view, viewport, ORCHESTRATOR, tick).lines().join("\n")
}

/// The same with every room of a task open in turn.
fn open_text(view: &View, viewport: (u16, u16)) -> String {
    let keys = view.tasks.iter().map(|task| format!("worker:{}", task.id));
    keys.map(|key| paint(view, viewport, &key, 0).lines().join("\n"))
        .collect()
}

/// The brief of the unit whose card is `key`.
fn with_brief<T>(view: &View, key: &str, read: impl Fn(&Brief<'_>) -> T) -> T {
    let units = crate::lean::tui::work_units::WorkUnits::new(view);
    read(&Brief::new(view, units.for_stage(key).unwrap()))
}

/// Everything the person of `key` says in turn.
fn says(view: &View, key: &str) -> String {
    with_brief(view, key, |brief| {
        let mut lines: Vec<String> = (0..12)
            .map(|turn| talk::speech(brief, turn * 400).join(" / "))
            .collect();
        lines.sort();
        lines.dedup();
        lines.join("\n")
    })
}

/// The reviewer of the task `office` settles `check`.
fn judge(view: &mut View, check: &str, status: &str) {
    view.apply(
        &json!({"seq": 51, "kind": "check", "plan_id": "p", "payload": {
        "id": "office", "task": "uuid", "check": check, "status": status}}),
    );
}

/// What the plan asks of the task `office`.
fn asked(view: &mut View) {
    let meta = view.task_meta.entry("office".into()).or_default();
    meta.acceptance_criteria = [("fine", "The door opens"), ("broken", "The lamp is lit")]
        .map(|(id, text)| crate::lean::tasks::AcceptanceCriterion {
            id: id.into(),
            text: text.into(),
        })
        .into();
}

/// The task `office` in round 3: `fine` holds, `broken` came back.
fn repair(view: &mut View) {
    asked(view);
    view.apply(
        &json!({"seq": 50, "kind": "task", "plan_id": "p", "payload": {
        "id": "office", "task": "uuid", "status": "reviewing", "round": 2}}),
    );
    for (check, status) in [("fine", "ok"), ("broken", "issue")] {
        judge(view, check, status);
    }
    set(view, "office", "working", true);
    let task = view.tasks.iter_mut().find(|task| task.id == "office");
    task.unwrap().round = 3;
}

#[test]
fn everybody_has_a_job_of_a_development_team_and_shows_what_the_agent_does() {
    let view = team();
    let shown = open_text(&view, (170, 60));
    for expected in [
        "Tech Lead",
        "Project Manager",
        "Research Engineer",
        "Software Engineer",
        "QA Engineer",
        "Technical Writer",
        "editing files",
        "Technical Writer · queued",
        // Who failed says what to press.
        "u unblocks",
    ] {
        assert!(shown.contains(expected), "{expected}: {shown}");
    }
    // A reviewer's work does not read like a worker's.
    let mut review = team();
    set(&mut review, "office", "reviewing", false);
    let agent = review.agents.get("worker:office").unwrap().clone();
    let running = Agent {
        running: true,
        ..agent
    };
    review.agents.insert("reviewer:office".into(), running);
    review
        .doing
        .insert("reviewer:office".into(), Doing::Searching);
    let shown = text(&review, (170, 60), 0);
    let sign = office().glyphs().reviewer;
    assert!(
        shown.contains(&format!("{sign} Draw the office")),
        "{shown}"
    );
    let state = "Code Reviewer · searching the code";
    assert!(shown.contains(state), "{shown}");
}

#[test]
fn every_title_fits_the_plate_of_the_narrowest_room_and_leaves_the_state_room() {
    let mut titles = std::collections::HashSet::new();
    for job in jobs::Job::ALL {
        assert!(job.title().width() <= 21, "{job:?}");
        assert!(
            titles.insert(job.title()),
            "{job:?} is called like another job"
        );
    }
}

#[test]
fn people_talk_about_the_checks_the_round_and_what_holds_them_up() {
    let mut view = team();
    repair(&mut view);
    let said = says(&view, "worker:office");
    assert!(
        said.contains("This does not hold yet. I am on it: / The lamp is lit"),
        "{said}"
    );
    assert!(!said.contains("The door opens"), "{said}");
    let said = says(&view, "worker:docs");
    assert_eq!(
        said,
        "I wait for these: / - Draw the office / - Test the kitchen"
    );
    let failed = view.tasks.iter_mut().find(|task| task.id == "checks");
    failed.unwrap().reason = Some("529 overloaded".into());
    assert_eq!(says(&view, "worker:checks"), "529 overloaded");
    let said = says(&view, ORCHESTRATOR);
    assert!(
        said.contains("This is stuck, and I work out how to go on: / Test the kitchen"),
        "{said}"
    );
    assert!(!said.contains("checks"), "nobody knows the ids: {said}");
    ask(&mut view);
    let said = says(&view, "worker:office");
    assert!(
        said.contains("I stop here until you decide: / cargo test"),
        "{said}"
    );
    // Another activity, other words and another screen.
    let mut reading = team();
    reading.doing.insert("worker:office".into(), Doing::Reading);
    assert_ne!(
        says(&team(), "worker:office"),
        says(&reading, "worker:office")
    );
    let act = |view: &View| with_brief(view, "worker:office", |brief| brief.act);
    assert_ne!(act(&team()), act(&reading));
}

#[test]
fn a_room_says_when_the_limit_that_parked_its_agent_resets() {
    let mut view = team();
    let shown = |view: &View| {
        with_brief(view, "worker:office", |brief| {
            brief.standing(&office()).1.into_owned()
        })
    };
    for (role, status, seq) in [
        ("worker:office", "working", 50),
        ("reviewer:office", "reviewing", 60),
    ] {
        set(&mut view, "office", status::WAITING, false);
        view.apply(&json!({"seq": seq, "kind": "turn_parked", "turn_id": role,
            "payload": {"role": role}}));
        assert_eq!(shown(&view), "parked");
        assert_eq!(
            says(&view, "worker:office"),
            "My usage limit is reached, / reset time unknown — polling."
        );
        let action = with_brief(&view, "worker:office", |brief| brief.action());
        assert_eq!(action, None, "it wakes by itself");
        set(&mut view, "office", status, false);
        view.apply(
            &json!({"seq": seq + 1, "kind": "turn_waking", "turn_id": role,
            "payload": {"role": role}}),
        );
        assert_ne!(shown(&view), "parked");
        view.agents.get_mut(role).unwrap().running = false;
    }
}

#[test]
fn what_stands_below_a_room_is_not_said_in_it_again() {
    let mut repairing = team();
    repair(&mut repairing);
    let mut asking = team();
    ask(&mut asking);
    let mut waiting = team();
    set(&mut waiting, "office", "waiting", false);
    let mut failed = team();
    set(&mut failed, "office", "failed", false);
    for view in [&mut waiting, &mut failed] {
        let task = view.tasks.iter_mut().find(|task| task.id == "office");
        task.unwrap().reason = Some("the oven is on fire".into());
    }
    let mut queued = team();
    set(&mut queued, "office", "queued", false);
    for view in [team(), repairing, asking, waiting, failed, queued] {
        let (first, second) = front(&view, "worker:office");
        let below = format!("{first} {second}").to_lowercase();
        for line in says(&view, "worker:office").split(['\n', '/']) {
            let line = line.trim().trim_end_matches(['.', ':']).to_lowercase();
            assert!(
                !line.is_empty() && !below.contains(&line),
                "{line}: {below}"
            );
        }
    }
}

#[test]
fn nothing_said_is_wider_than_its_bubble() {
    let mut view = team();
    repair(&mut view);
    let long = "Zażółć gęślą jaźń 東京 👩‍💻 ".repeat(6);
    for task in &mut view.tasks {
        task.title.clone_from(&long);
        task.reason = Some(long.clone());
    }
    for key in [
        ORCHESTRATOR,
        "worker:office",
        "worker:checks",
        "worker:docs",
    ] {
        for (columns, most) in [(20, 1), (talk::COLUMNS, 3), (talk::WIDE, talk::TALL)] {
            for turn in 0..12 {
                with_brief(&view, key, |brief| {
                    let speech = talk::speech(brief, turn * 400);
                    let rows = talk::rows(&speech, columns, most);
                    assert!((1..=most).contains(&rows.len()), "{key}: {rows:?}");
                    assert!(
                        rows.iter().all(|row| row.width() <= columns),
                        "{key}: {rows:?}"
                    );
                });
            }
        }
    }
}

#[test]
fn the_board_and_the_strip_show_how_far_the_checks_are() {
    use props::Note;
    let mut view = team();
    repair(&mut view);
    let board = |view: &View| with_brief(view, "worker:office", |brief| brief.board());
    // The goal is the third check, and nobody has judged it yet.
    assert_eq!(
        board(&view).notes,
        [Note::Passed, Note::InRepair, Note::Open]
    );
    assert_eq!(board(&view).round, 3);
    let (first, second) = front(&view, "");
    assert!(first.trim_end().ends_with("✓ 1/3"), "{first}");
    assert!(second.contains(" round 3 · "), "{second}");
    // However many checks there are, what did not hold is on the board.
    for index in 0..40 {
        judge(&mut view, &format!("c{index}"), "ok");
    }
    judge(&mut view, "broken", "issue");
    let notes = board(&view).notes;
    assert!(
        notes.len() <= 8 && notes.contains(&Note::InRepair),
        "{notes:?}"
    );
}

#[test]
fn lines_stay_long_enough_to_be_read() {
    let mut view = team();
    repair(&mut view);
    for key in ["worker:office", ORCHESTRATOR] {
        with_brief(&view, key, |brief| {
            let said = |tick| talk::speech(brief, tick);
            let mut last = None;
            let mut changes = Vec::new();
            for tick in 0..6000 {
                let line = Some(said(tick));
                if line != last {
                    changes.push(tick);
                    last = line;
                }
            }
            // Ticks are tenths of a second.
            let stays = changes[1..].windows(2).map(|pair| pair[1] - pair[0]);
            assert!(
                stays.clone().all(|ticks| ticks >= 200),
                "{key}: {changes:?}"
            );
            assert!(changes.len() > 3, "{key} always says the same: {changes:?}");
        });
    }
}

#[test]
fn a_viewport_without_room_for_a_room_keeps_the_cards() {
    let view = team();
    let graph = graph(&view, (40, 12));
    assert!(!graph.office);
    let shown = text(&view, (40, 12), 0);
    assert!(!shown.contains("Tech Lead"), "{shown}");
}

#[test]
fn what_an_agent_does_reaches_its_room_only_in_its_own_conversation() {
    use crate::lean::tui::{App, contracts::Update};
    let mut app = App::test_app();
    let update = |app: &App, conversation: &str, doing| Update::Doing {
        conversation: app.conversation_key(conversation),
        generation: app.generation,
        roles: [(ORCHESTRATOR.to_owned(), doing)].into(),
        quiet_since: [(ORCHESTRATOR.to_owned(), doing as i64)].into(),
    };
    let own = update(&app, &app.conversation, Doing::Browsing);
    let other = update(&app, "other", Doing::Running);
    app.apply_update(own);
    app.apply_update(other);
    assert_eq!(app.view.doing.get(ORCHESTRATOR), Some(&Doing::Browsing));
    let since = app.view.quiet_since.get(ORCHESTRATOR);
    assert_eq!(since, Some(&(Doing::Browsing as i64)));
}

/// The writer of the task `office` changed this much.
fn change(view: &mut View, files: u64, added: u64, removed: u64) {
    let stat = crate::lean::git::ChangeStat {
        files,
        added,
        removed,
    };
    let task = view.tasks.iter_mut().find(|task| task.id == "office");
    task.unwrap().uuid = Some("uuid-office".into());
    view.changes.insert("uuid-office".into(), stat);
}

#[test]
fn a_room_tells_how_much_its_writer_changed() {
    let mut view = team();
    let shown = |view: &View| text(view, (170, 60), 0);
    assert!(!shown(&view).contains(" files +"), "nothing is known yet");
    change(&mut view, 0, 0, 0);
    assert!(!shown(&view).contains("0 files"), "nothing is no news");
    change(&mut view, 4, 120, 36);
    assert_eq!(shown(&view).matches(" 4 files +120 −36 ").count(), 1);
    change(&mut view, 1, 12_345, 0);
    assert!(shown(&view).contains(" 1 file +12.3k −0 "));
    // Words in the room itself come first: the sign is whole or not there.
    ask(&mut view);
    let graph = graph(&view, (118, 44));
    let node = graph.node("worker:office").unwrap();
    let mut canvas = Canvas::new_window(0, node.y - 1, 118, 20);
    let relations = Relations::default();
    graph.render_with(&view, &mut canvas, relations, &node.key, &office(), 0);
    let shown = canvas.lines().join("\n");
    assert!(shown.contains("I stop here until you decide:"), "{shown}");
    assert!(!shown.contains("12.3k") || shown.contains(" 1 file +12.3k −0 "));
}

#[test]
fn counted_changes_reach_only_their_own_conversation() {
    use crate::lean::tui::{App, contracts::Update};
    let mut app = App::test_app();
    let stat = crate::lean::git::ChangeStat {
        files: 2,
        added: 3,
        removed: 1,
    };
    let own = app.active_conversation_key();
    let mut other = own.clone();
    other.conversation = "other".into();
    for (conversation, tasks) in [
        (own, [("uuid".to_owned(), stat)].into()),
        (other, [].into()),
    ] {
        app.apply_update(Update::Changes {
            conversation,
            generation: app.generation,
            tasks,
        });
    }
    assert_eq!(app.view.changes.get("uuid"), Some(&stat));
}

/// The project's own checks are at `step` with the result of `office`.
fn check(view: &mut View, step: crate::lean::tui::view::CheckStep) {
    let task = view.tasks.iter_mut().find(|task| task.id == "office");
    task.unwrap().check = Some(crate::lean::tui::view::ProjectCheck {
        step,
        since_ms: None,
    });
    view.agents.get_mut("worker:office").unwrap().running = false;
}

fn running(command: &str, at_base: bool) -> crate::lean::tui::view::CheckStep {
    crate::lean::tui::view::CheckStep::Running {
        command: command.into(),
        position: 2,
        total: 3,
        at_base,
        log: "check.log".into(),
    }
}

#[test]
fn who_handed_in_waits_for_ci_while_the_project_checks_run() {
    use crate::lean::tui::view::CheckStep;
    let mut view = team();
    check(&mut view, running("make test", false));
    let shown = text(&view, (118, 44), 0);
    assert!(
        shown.contains("Software Engineer · project checks"),
        "{shown}"
    );
    let mut said = |step| {
        check(&mut view, step);
        says(&view, "worker:office")
    };
    for (command, own) in [
        ("make test", "The tests are running."),
        (
            "./mvnw -q -B -DskipTests package",
            "The project is building.",
        ),
        (
            "./cargo.sh clippy --all-targets",
            "The linter reads every line.",
        ),
        ("./cargo.sh fmt --check", "CI looks for crooked lines."),
        ("python3 hologram.py check", "I wait for CI."),
    ] {
        let said = said(running(command, false));
        assert!(
            said.contains(&format!("{own} / 2 of 3: {command}")),
            "{said}"
        );
        assert!(said.contains("I wait for CI."), "{said}");
        assert!(said.lines().count() >= 3, "always the same: {said}");
    }
    // Nobody says a script aloud, but it still tells what it does.
    let script = "if [ -f tests/run_parallel.py ]; then python3 tests/run_parallel.py; else ./cargo.sh test; fi";
    let told = said(running(script, false));
    assert!(
        told.contains("The tests are running. / Check 2 of 3."),
        "{told}"
    );
    assert!(!told.contains("python3"), "{told}");
    let told = said(running("make test", true));
    assert!(
        told.contains("Is that my fault?") && !told.contains("I wait"),
        "{told}"
    );
    let told = said(CheckStep::Waiting);
    assert!(told.contains("I am in line for CI."), "{told}");
    assert!(told.lines().count() >= 3, "{told}");
    // A check that runs already goes on while the session is paused.
    view.paused = true;
    assert!(says(&view, "worker:office").contains("I am in line for CI."));
}

#[test]
fn a_check_command_is_told_by_its_first_telling_word() {
    use talk::ci::Kind;
    for (command, kind) in [
        ("uv run --extra dev ruff check src tests", Some(Kind::Lint)),
        ("python3 -m compileall -q .", Some(Kind::Build)),
        ("npm run test:unit", Some(Kind::Test)),
        ("make deps && make test", Some(Kind::Test)),
        ("sh scripts/lint.sh", Some(Kind::Lint)),
        ("bash -n install.sh", None),
        ("", None),
    ] {
        assert_eq!(Kind::of(command), kind, "{command}");
    }
}

#[test]
fn the_app_shows_the_office_in_its_graph_even_in_a_small_terminal() {
    use crate::lean::tui::{App, contracts::Screen};
    use ratatui::{Terminal, backend::TestBackend};
    for (width, height) in [(150, 50), (80, 24)] {
        let mut app = App::test_app();
        app.view = team();
        app.office_view = true;
        app.navigation.screen = Screen::Graph;
        app.selected = "worker:office".into();
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        // The first frame learns the viewport the layout then uses.
        for _ in 0..2 {
            terminal
                .draw(|frame| app.draw_with_theme(frame, &office()))
                .unwrap();
        }
        let shown: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(
            shown.contains("Software Engineer · editing files"),
            "{width}x{height}: {shown}"
        );
    }
}

/// Moves the task `id` to `status`, its worker running or not.
fn set(view: &mut View, id: &str, status: &str, running: bool) {
    let task = view.tasks.iter_mut().find(|task| task.id == id).unwrap();
    task.status = status.into();
    if let Some(agent) = view.agents.get_mut(&format!("worker:{id}")) {
        agent.running = running;
    }
}

/// What stands below the room of the task `office`: the task with what came of
/// it, then who is on it and how it goes.
fn front(view: &View, selected: &str) -> (String, String) {
    let viewport = (170, 60);
    let graph = focused(view, viewport, selected);
    let node = graph.node("worker:office").unwrap();
    let mut canvas = paint(view, viewport, selected, 0);
    let mut row = |y| {
        (node.x..node.right())
            .map(|x| Canvas::glyph(canvas.cell(x, y).unwrap()).to_owned())
            .collect::<String>()
    };
    let bottom = node.y + node.height;
    (row(bottom - 2), row(bottom - 1))
}

/// The agent of the task `office` waits for an answer.
fn ask(view: &mut View) {
    view.apply(
        &json!({"seq": 90, "kind": "approval_requested", "plan_id": "p", "payload": {
"request": "r", "role": "worker:office", "provider": "claude",
            "summary": "cargo test", "decider": "user",
            "options": [{"id": "yes", "label": "Yes", "decision": "allow"}]}}),
    );
}

#[test]
fn what_to_act_on_outranks_what_holds_the_work_back() {
    let theme = office();
    let paused = theme.glyphs().paused;
    let failed = theme.glyphs().failed;
    let mut view = team();
    let mut says = |change: &dyn Fn(&mut View), sign: &str, state: &str, aside: &str| {
        change(&mut view);
        let (first, second) = front(&view, "");
        let title = format!("{sign} Draw the office");
        assert!(first.contains(&title), "{title}: {first}");
        assert!(first.contains(aside), "{state}, {aside}: {first}");
        let state = format!("Software Engineer · {state}");
        assert!(second.contains(&state), "{state}: {second}");
    };
    says(&|view| view.paused = true, paused, "paused", "");
    says(
        &|view| {
            view.paused = false;
            view.execution_queue.insert("worker:office".into(), 2);
        },
        "2 ⏸",
        "in line",
        "",
    );
    says(
        &|view| {
            view.execution_queue.clear();
            view.task_meta.entry("office".into()).or_default().deferred = true;
        },
        paused,
        "held",
        "",
    );
    // A stopped task says so even when held.
    says(
        &|view| set(view, "office", "failed", false),
        failed,
        "failed",
        "u unblocks",
    );
    says(
        &|view| set(view, "office", "needs_user", false),
        "!",
        "needs you",
        "u unblocks",
    );
    says(
        &|view| set(view, "office", "coordinating", false),
        paused,
        "blocked",
        "with orchestrator",
    );
    says(&ask, "!", "needs your decision", "answer below");
    says(
        &|view| {
            view.approvals.clear();
            view.task_meta.get_mut("office").unwrap().deferred = false;
            set(view, "office", "waiting", false);
        },
        paused,
        "waiting",
        "u unblocks",
    );
    says(
        &|view| set(view, "office", "cancelled", false),
        "–",
        "cancelled",
        "",
    );
    says(
        &|view| set(view, "office", "approved", false),
        theme.glyphs().done,
        "done",
        "",
    );
}

#[test]
fn the_room_offers_u_only_where_it_reaches_what_stopped() {
    use crate::lean::tui::view::TaskMeta;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let mut view = team();
    view.apply(
        &json!({"seq": 1, "kind": "plan_proposed", "plan_id": "p", "payload": {
        "tasks": [
            {"id": "opt", "title": "Weigh the looks", "goal": "g", "kind": "options",
                "depends_on": [], "change_kind": "none"},
            {"id": "office", "title": "Draw the office", "goal": "g", "kind": "implementation",
                "depends_on": ["opt"], "change_kind": "code"},
        ]}}),
    );
    view.task_meta.insert(
        "opt".into(),
        TaskMeta {
            options_for: Some("office".into()),
            ..TaskMeta::default()
        },
    );
    view.plan = Some("p".into());
    view.agents.clear();
    view.doing.clear();
    set(&mut view, "opt", "failed", false);
    set(&mut view, "office", "queued", false);
    let (first, second) = front(&view, "worker:office");
    assert!(second.contains("failed"), "{second}");
    // `u` would open the queued owner: say how to get to the failed stage.
    assert!(first.contains("Tab to Solutions Engineer · u"), "{first}");
    assert!(!first.contains("u unblocks"), "{first}");
    // Those keys do reach it.
    let mut app = crate::lean::tui::App::test_app();
    app.view = std::mem::take(&mut view);
    app.navigation.screen = crate::lean::tui::Screen::Graph;
    app.navigation.background_focus = crate::lean::tui::contracts::Focus::Graph;
    app.selected = "worker:office".into();
    for code in [KeyCode::Tab, KeyCode::Char('u')] {
        app.key(KeyEvent::new(code, KeyModifiers::NONE));
    }
    assert_eq!(app.unblock.take().map(|open| open.task), Some("opt".into()));
    view = std::mem::take(&mut app.view);

    set(&mut view, "opt", "approved", false);
    set(&mut view, "office", "failed", false);
    let (first, _) = front(&view, "worker:office");
    assert!(first.contains("u unblocks"), "{first}");
}

#[test]
fn a_stopped_final_audit_offers_its_retry() {
    let mut view = team();
    for id in ["map", "office", "checks", "docs"] {
        set(&mut view, id, "approved", false);
    }
    view.apply(
        &json!({"seq": 80, "kind": "turn_started", "plan_id": "p", "payload": {
        "role": "auditor", "provider": "claude"}}),
    );
    view.apply(
        &json!({"seq": 81, "kind": "turn_finished", "plan_id": "p", "payload": {
        "role": "auditor", "status": "failed", "error": "audit CLI crashed"}}),
    );
    assert!(view.audit_retryable());
    let viewport = (170, 60);
    let graph = graph(&view, viewport);
    let node = graph.node(AUDITOR).unwrap();
    let mut canvas = paint(&view, viewport, AUDITOR, 0);
    let row: String = (node.x..node.right())
        .map(|x| Canvas::glyph(canvas.cell(x, node.y + node.height - 2).unwrap()).to_owned())
        .collect();
    assert!(row.contains("u unblocks"), "{row}");
}
