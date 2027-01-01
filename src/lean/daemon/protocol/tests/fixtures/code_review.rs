//! Frozen messages of the code review requests.

use super::Fixture;
use crate::lean::code_review::{CheckStatus, Choices, FixRounds, Offered, Scope, Topic};
use crate::lean::daemon::protocol::{ConversationRequest as Q, Request};
use crate::lean::tasks::{AgentSet, OptionalAgent};
use serde_json::{Value, json};

pub(in super::super) fn fixtures() -> Vec<Fixture> {
    vec![
        resolve_scope(),
        suggest_scopes(),
        code_review(),
        skipped(),
        files(),
        findings(),
        finding(),
        start(),
        choose(),
        agent_findings(),
        stop(),
        resume(),
        restart_review_agent(),
        mark(),
        preview_fix(),
        fix_findings(),
        set_fix_rounds(),
        answer_review_offer(),
    ]
}

/// A request whose fields are all required.
fn required(request: Q, expected: Value) -> Fixture {
    Fixture {
        request: Request::Conversation(request),
        expected,
        defaults: json!({}),
        optional: &[],
        omitted: &[],
    }
}

/// A change whose only optional field is its operation id.
fn change(request: Q, expected: Value) -> Fixture {
    Fixture {
        defaults: json!({"operation_id":null}),
        optional: &["operation_id"],
        ..required(request, expected)
    }
}

/// A frontend from before names no topic, and none is sent for the usual one.
fn resolve_scope() -> Fixture {
    let (from, to) = ("main".into(), "topic".into());
    Fixture {
        defaults: json!({"topic":"everything"}),
        omitted: &["topic"],
        ..required(
            Q::ResolveReviewScope {
                conversation: "c".into(),
                scope: Scope::Range { from, to },
                topic: Topic::Security,
            },
            json!({"op":"resolve_review_scope","conversation":"c","scope":{"range":{"from":"main","to":"topic"}},
                "topic":"security"}),
        )
    }
}

fn suggest_scopes() -> Fixture {
    required(
        Q::SuggestReviewScopes {
            conversation: "c".into(),
            offered: Offered::Revisions,
        },
        json!({"op":"suggest_review_scopes","conversation":"c","offered":"revisions"}),
    )
}

fn code_review() -> Fixture {
    required(
        Q::CodeReview {
            conversation: "c".into(),
        },
        json!({"op":"code_review","conversation":"c"}),
    )
}

fn skipped() -> Fixture {
    let request = Q::ReviewSkipped {
        conversation: "c".into(),
        after_path: "src/a.rs".into(),
        limit: Some(7),
    };
    let expected =
        json!({"op":"review_skipped","conversation":"c","after_path":"src/a.rs","limit":7});
    Fixture {
        defaults: json!({"after_path":"","limit":null}),
        optional: &["limit"],
        ..required(request, expected)
    }
}

fn files() -> Fixture {
    let request = Q::ReviewFiles {
        conversation: "c".into(),
        after_path: "src/a.rs".into(),
        limit: Some(7),
        path: Some("src/b.rs".into()),
        states: vec![CheckStatus::NotReached],
        text: "nesting".into(),
    };
    let expected = json!({"op":"review_files","conversation":"c","after_path":"src/a.rs",
        "limit":7,"path":"src/b.rs","states":["not_reached"],"text":"nesting"});
    Fixture {
        defaults: json!({"after_path":"","limit":null,"path":null,"states":[],"text":""}),
        optional: &["limit", "path"],
        ..required(request, expected)
    }
}

fn findings() -> Fixture {
    let request = Q::ReviewFindings {
        conversation: "c".into(),
        after_revision: 4,
        after_number: 600,
        limit: Some(7),
    };
    let expected = json!({"op":"review_findings","conversation":"c","after_revision":4,"after_number":600,"limit":7});
    Fixture {
        defaults: json!({"after_revision":0,"after_number":0,"limit":null}),
        optional: &["limit"],
        ..required(request, expected)
    }
}

fn finding() -> Fixture {
    required(
        Q::ReviewFinding {
            conversation: "c".into(),
            finding: "f".into(),
        },
        json!({"op":"review_finding","conversation":"c","finding":"f"}),
    )
}

fn start() -> Fixture {
    let start = change(
        Q::StartCodeReview {
            conversation: "c".into(),
            operation_id: Some("o".into()),
            scope: Scope::Paths(vec!["src".into()]),
            commit: "abc".into(),
            choices: Some(CHOICES),
        },
        json!({"op":"start_code_review","conversation":"c","operation_id":"o","scope":{"paths":["src"]},"commit":"abc",
            "choices":{"reviewers":24,"trifles":true,"topic":"security"}}),
    );
    // Earlier clients send no choices.
    Fixture {
        defaults: json!({"operation_id":null,"choices":null}),
        optional: &["operation_id", "choices"],
        ..start
    }
}

const CHOICES: Choices = Choices {
    reviewers: 24,
    trifles: true,
    topic: Topic::Security,
};

fn choose() -> Fixture {
    change(
        Q::ChooseForCodeReview {
            conversation: "c".into(),
            operation_id: Some("o".into()),
            choices: CHOICES,
        },
        json!({"op":"choose_for_code_review","conversation":"c","operation_id":"o",
            "choices":{"reviewers":24,"trifles":true,"topic":"security"}}),
    )
}

fn agent_findings() -> Fixture {
    required(
        Q::ReviewAgentFindings {
            conversation: "c".into(),
            role: "code-reviewer:3".into(),
        },
        json!({"op":"review_agent_findings","conversation":"c","role":"code-reviewer:3"}),
    )
}

fn stop() -> Fixture {
    change(
        Q::StopCodeReview {
            conversation: "c".into(),
            operation_id: Some("o".into()),
        },
        json!({"op":"stop_code_review","conversation":"c","operation_id":"o"}),
    )
}

fn resume() -> Fixture {
    change(
        Q::ContinueCodeReview {
            conversation: "c".into(),
            operation_id: Some("o".into()),
        },
        json!({"op":"continue_code_review","conversation":"c","operation_id":"o"}),
    )
}

fn restart_review_agent() -> Fixture {
    change(
        Q::RestartReviewAgent {
            conversation: "c".into(),
            operation_id: Some("o".into()),
            role: "code-reviewer:1".into(),
        },
        json!({"op":"restart_review_agent","conversation":"c","operation_id":"o","role":"code-reviewer:1"}),
    )
}

fn mark() -> Fixture {
    change(
        Q::MarkFindings {
            conversation: "c".into(),
            operation_id: Some("o".into()),
            ids: vec!["f".into()],
            marked: true,
        },
        json!({"op":"mark_findings","conversation":"c","operation_id":"o","ids":["f"],"marked":true}),
    )
}

fn preview_fix() -> Fixture {
    required(
        Q::PreviewFix {
            conversation: "c".into(),
        },
        json!({"op":"preview_fix","conversation":"c"}),
    )
}

fn fix_findings() -> Fixture {
    change(
        Q::FixFindings {
            conversation: "c".into(),
            operation_id: Some("o".into()),
            token: "t".into(),
            agents: AgentSet::NONE.with(OptionalAgent::Testing),
        },
        json!({"op":"fix_findings","conversation":"c","operation_id":"o","token":"t","agents":["testing"]}),
    )
}

fn set_fix_rounds() -> Fixture {
    let request = change(
        Q::SetFixRounds {
            conversation: "c".into(),
            operation_id: Some("o".into()),
            rounds: Some(FixRounds {
                agents: Some(AgentSet::NONE.with(OptionalAgent::Testing)),
                accept_plans: true,
            }),
        },
        json!({"op":"set_fix_rounds","conversation":"c","operation_id":"o",
            "rounds":{"agents":["testing"],"accept_plans":true}}),
    );
    Fixture {
        defaults: json!({"operation_id":null,"rounds":null}),
        optional: &["operation_id", "rounds"],
        ..request
    }
}

fn answer_review_offer() -> Fixture {
    change(
        Q::AnswerReviewOffer {
            conversation: "c".into(),
            operation_id: Some("o".into()),
            accept: true,
        },
        json!({"op":"answer_review_offer","conversation":"c","operation_id":"o","accept":true}),
    )
}
