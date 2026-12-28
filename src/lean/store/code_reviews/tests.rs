use super::*;
use crate::config::CodeReviewUse;
use crate::lean::code_review::{
    Check, CheckResult, CheckStatus, Choices, FindingState, NewFinding, Origin, Outcome, PartFile,
    Scope, Severity, Skipped, Source, Work,
};
use crate::lean::code_size::Limits;
use std::path::PathBuf;
use tempfile::TempDir;

#[path = "tests/locks.rs"]
mod locks;
#[path = "tests/marks.rs"]
mod marks;
#[path = "tests/repeats.rs"]
mod repeats;
#[path = "tests/storage.rs"]
mod storage;
#[path = "tests/texts.rs"]
mod texts;

/// A store with one conversation in a directory that outlives reopening.
struct Fixture {
    directory: TempDir,
    store: Store,
    conversation: String,
}

impl Fixture {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("core.db")).unwrap();
        let conversation = store.create_conversation("/p").unwrap().id;
        Self {
            directory,
            store,
            conversation,
        }
    }

    fn database(&self) -> PathBuf {
        self.directory.path().join("core.db")
    }

    fn reopen(self) -> Self {
        let database = self.database();
        drop(self.store);
        Self {
            store: Store::open(&database).unwrap(),
            ..self
        }
    }

    fn review(&self) -> String {
        let created = self
            .store
            .create_code_review(&self.conversation, &new_review());
        created.unwrap()
    }

    fn read(&self) -> CodeReview {
        self.store.code_review(&self.conversation).unwrap().unwrap()
    }

    /// A turn of the agent of `role`, which has taken up `work`.
    fn turn_on(&self, review: &str, role: &str, work: Work) -> String {
        let store = &self.store;
        store.take_up_review_work(review, role, work).unwrap();
        let turn = store.start_turn(&self.conversation, role, "codex", 0, None);
        turn.unwrap().id
    }

    /// Finishes part 0 of `review` with these findings and returns them.
    fn findings(&self, review: &str, findings: Vec<NewFinding>) -> Vec<ReviewFinding> {
        let done = PartDone {
            findings,
            ..PartDone::default()
        };
        self.store
            .finish_code_review_part(review, 0, &done)
            .unwrap();
        self.page(review, (0, 0), usize::MAX >> 1)
    }

    /// Candidates and rejected ones too, which no page lists.
    fn every_id(&self, review: &str) -> Vec<String> {
        let db = self.store.db();
        let sql = "SELECT id FROM code_review_findings WHERE review=?1 ORDER BY number";
        let mut statement = db.prepare(sql).unwrap();
        let ids = statement.query_map([review], |row| row.get(0)).unwrap();
        ids.collect::<std::result::Result<_, _>>().unwrap()
    }

    /// Records an outcome as a recheck does.
    fn set_outcome(&self, review: &str, id: &str, outcome: Outcome, note: &str) {
        let _content_write = self.store.content_write.lock().unwrap();
        let mut db = self.store.db();
        let tx = db.transaction().unwrap();
        let set = self.store.write_outcome(&tx, review, id, (outcome, note));
        set.unwrap();
        tx.commit().unwrap();
    }

    fn page(&self, review: &str, after: (u64, u32), limit: usize) -> Vec<ReviewFinding> {
        let page = self.store.code_review_findings(review, after, limit);
        page.unwrap()
    }
}

fn new_review() -> NewCodeReview {
    let part = |kind, check: &str| NewReviewPart {
        reviewer: None,
        kind,
        files: vec![PartFile {
            path: "src/lib.rs".into(),
            first_line: 1,
            last_line: 40,
        }],
        checks: vec![check.into()],
    };
    NewCodeReview {
        id: crate::id(),
        scope: Scope::Range {
            from: "a".into(),
            to: "b".into(),
        },
        snapshot: "abc123".into(),
        base: Some("def456".into()),
        inventory: vec![Check {
            id: "R001".into(),
            source: Source::Hygiene,
            text: "No handle leaks".into(),
            enabled: true,
            used: CodeReviewUse::All,
        }],
        limits: Limits::default(),
        choices: Choices::for_scope(&Scope::Project),
        parts: vec![
            part(PartKind::Judged, "R001"),
            part(PartKind::Judged, "R001"),
            part(PartKind::Summary, "R002"),
        ],
        skipped: ["b.bin", "a.lock", "c.key"].map(skipped).into(),
    }
}

fn skipped(path: &str) -> Skipped {
    Skipped {
        path: path.into(),
        reason: format!("{path}: permission denied"),
        unreadable: path == "c.key",
    }
}

fn finding(state: FindingState) -> NewFinding {
    NewFinding {
        check: "R001".into(),
        origin: Origin::Judged,
        severity: Severity::High,
        state,
        path: Some("src/lib.rs".into()),
        line: Some(3),
        end_line: Some(5),
        function: Some("open".into()),
        problem: "Leaks a handle".into(),
        evidence: String::new(),
        suggestion: String::new(),
    }
}

fn result(status: CheckStatus, note: &str) -> CheckResult {
    CheckResult {
        check: "R001".into(),
        status,
        note: note.into(),
    }
}
