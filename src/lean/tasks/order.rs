//! The order that the kinds of the tasks of a plan imply.
use super::*;

/// Checks that a design follows the analysis, the code follows the design,
/// the gates follow the code and the delivery follows everything. Tasks of
/// `preserved` are done already, so nothing is asked of them.
pub fn validate_order(tasks: &[TaskContract], preserved: &BTreeSet<String>) -> crate::Result<()> {
    let open = |task: &&TaskContract| !preserved.contains(&task.id);
    let writers: Vec<_> = tasks
        .iter()
        .filter(|task| task.changes_code() && !task.quality_gate)
        .filter(open)
        .collect();
    if writers.is_empty() {
        return Ok(());
    }
    let preparing = |kind| {
        let before = tasks.iter().filter(move |task| task.kind == kind);
        before.filter(|task| prepares(tasks, task, &writers))
    };
    for design in preparing(WorkKind::Architecture).filter(open) {
        require_inputs(tasks, design, preparing(WorkKind::Analysis))?;
    }
    for gate in tasks.iter().filter(|task| task.quality_gate) {
        require_inputs(tasks, gate, writers.iter().copied())?;
    }
    for writer in &writers {
        require_inputs(tasks, writer, preparing(WorkKind::Architecture))?;
    }
    let is_delivery = |task: &&TaskContract| task.kind == WorkKind::Delivery;
    for delivery in tasks.iter().filter(is_delivery).filter(open) {
        let rest = tasks.iter().filter(|task| !is_delivery(task));
        require_inputs(tasks, delivery, rest)?;
    }
    Ok(())
}

/// Whether `task` reads the project for `writers` instead of checking them.
fn prepares(tasks: &[TaskContract], task: &TaskContract, writers: &[&TaskContract]) -> bool {
    let dependencies = graph::dependencies_of(tasks, &task.id);
    let mut writers = writers.iter();
    !task.changes_code() && !writers.any(|writer| dependencies.contains(writer.id.as_str()))
}

fn require_inputs<'a>(
    tasks: &[TaskContract],
    consumer: &TaskContract,
    producers: impl Iterator<Item = &'a TaskContract>,
) -> crate::Result<()> {
    let dependencies = graph::dependencies_of(tasks, &consumer.id);
    for producer in producers {
        crate::require(
            dependencies.contains(producer.id.as_str()),
            &format!(
                "task {} must depend on {} ({})",
                consumer.id,
                producer.id,
                work_kind_name(producer.kind)
            ),
        )?;
    }
    Ok(())
}

/// `specs` after an analysis and a design of their own, with the default gates.
#[cfg(test)]
pub(crate) fn prepared_fixture(mut specs: Vec<TaskContract>) -> Vec<TaskContract> {
    if !specs.iter().any(TaskContract::changes_code) {
        return specs;
    }
    for writer in specs.iter_mut().filter(|task| task.changes_code()) {
        writer.depends_on.push("design".into());
    }
    for (id, kind, depends_on) in [
        ("analysis", WorkKind::Analysis, vec![]),
        ("design", WorkKind::Architecture, vec!["analysis"]),
    ] {
        specs.push(
            serde_json::from_value(serde_json::json!({
                "id": id, "title": id, "goal": format!("Prepare the {id}"), "kind": kind,
                "change_kind": "none", "depends_on": depends_on,
                "acceptance_criteria": [{"id": "C1", "text": "The writer can start"}],
            }))
            .unwrap(),
        );
    }
    order_graph(with_options(with_gates(
        specs,
        &AgentSet::default(),
        &Default::default(),
    )))
    .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Vec<TaskContract> {
        let writer = serde_json::from_value(serde_json::json!({"id":"writer","title":"Implement","goal":"Deliver behavior","kind":"implementation","change_kind":"code","acceptance_criteria":[{"id":"C1","text":"Behavior works"}]})).unwrap();
        prepared_fixture(vec![writer])
    }

    #[test]
    fn a_plan_that_prepares_builds_and_checks_is_in_order() {
        let plan = fixture();
        validate_order(&plan, &BTreeSet::new()).unwrap();
        assert!(depends_transitively(&plan, "design", "analysis"));
        assert!(depends_transitively(&plan, "writer", "design"));
        assert_eq!(plan.iter().filter(|task| task.quality_gate).count(), 3);
    }

    #[test]
    fn preparation_is_optional_but_must_come_before_what_it_prepares() {
        let plan = fixture();
        let mut unprepared: Vec<_> = plan
            .iter()
            .filter(|task| !["analysis", "design"].contains(&task.id.as_str()))
            .cloned()
            .collect();
        for task in &mut unprepared {
            task.depends_on.retain(|id| id != "design");
        }
        validate_order(&unprepared, &BTreeSet::new()).unwrap();
        for (consumer, producer) in [("design", "analysis"), ("writer", "design")] {
            let mut broken = plan.clone();
            let task = broken.iter_mut().find(|task| task.id == consumer);
            task.unwrap().depends_on.clear();
            let error = validate_order(&broken, &BTreeSet::new()).unwrap_err();
            let expected = format!("task {consumer} must depend on {producer}");
            assert!(error.to_string().contains(&expected), "{error}");
        }
    }

    #[test]
    fn an_authored_audit_does_not_replace_the_final_one() {
        let mut plan = fixture();
        let last = plan.iter().find(|t| t.id == "security-performance-audit");
        let mut early = last.unwrap().clone();
        early.id = "early-security".into();
        early.quality_gate = false;
        early.depends_on.clear();
        plan.push(early);
        let plan = with_gates(plan, &AgentSet::default(), &Default::default());
        let audits = plan
            .iter()
            .filter(|t| t.kind == WorkKind::SecurityPerformance);
        assert_eq!(audits.count(), 2);
        for earlier in ["writer", "code-quality"] {
            assert!(depends_transitively(
                &plan,
                "security-performance-audit",
                earlier
            ));
        }
    }

    #[test]
    fn nothing_is_asked_of_work_that_is_done() {
        let mut writer = fixture().into_iter().find(|t| t.id == "writer").unwrap();
        writer.depends_on.clear();
        let design = fixture().into_iter().find(|t| t.id == "design").unwrap();
        let plan = [design, writer];
        assert!(validate_order(&plan, &BTreeSet::new()).is_err());
        validate_order(&plan, &BTreeSet::from(["writer".into()])).unwrap();
    }
}
