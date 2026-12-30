use super::*;
use std::fs;
use tempfile::TempDir;

struct Fixture {
    directory: TempDir,
    core: Arc<Core>,
    conversation: String,
    project: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path().join("project");
        fs::create_dir(&project).unwrap();
        git::ok(&project, &["init", "-q", "-b", "main"]).unwrap();
        fs::write(project.join("source.txt"), "original").unwrap();
        git::commit_all(&project, git::CommitPurpose::TestFixture).unwrap();
        let core = Core::open_example(&directory.path().join("state"));
        let conversation = core.start(&project).unwrap().id;
        Self {
            directory,
            core,
            conversation,
            project,
        }
    }

    /// The session's checkout on its branch, with one commit of its own.
    fn worked(&self) -> PathBuf {
        let session = self
            .core
            .session_worktree(&self.conversation, &self.project);
        let session = session.unwrap();
        write_and_commit(&session, "work.txt");
        session
    }

    fn merge(&self) {
        let branch = self.branch();
        git::ok(&self.project, &["merge", "-q", "--ff-only", &branch]).unwrap();
        write_and_commit(&self.project, "later.txt");
    }

    fn branch(&self) -> String {
        let branch = self.core.persisted_session_branch(&self.conversation);
        branch.unwrap().unwrap()
    }

    /// The branch the next plan starts from, after the session caught up. Its
    /// commit is the one the session's branch then has.
    fn start(&self) -> String {
        let start = self.core.next_plan_start(&self.conversation, &self.project);
        let start = start.unwrap();
        let caught_up = self
            .core
            .catch_up_with_main(&self.conversation, &self.project, &start);
        caught_up.unwrap();
        assert_eq!(start.commit, self.tip(&self.branch()));
        start.branch
    }

    fn tip(&self, reference: &str) -> String {
        git::ok(&self.project, &["rev-parse", reference]).unwrap()
    }

    /// Ends the session's checkout, as completing the session does.
    fn remove_checkout(&self, session: &Path) {
        let session = session.to_string_lossy();
        git::ok(&self.project, &["worktree", "remove", &session]).unwrap();
    }
}

fn write_and_commit(checkout: &Path, file: &str) {
    fs::write(checkout.join(file), file).unwrap();
    git::commit_all(checkout, git::CommitPurpose::TestFixture).unwrap();
}

#[test]
fn a_session_without_work_of_its_own_starts_from_main() {
    let fixture = Fixture::new();

    let start = fixture
        .core
        .next_plan_start(&fixture.conversation, &fixture.project);

    let start = start.unwrap();
    assert_eq!(
        (start.branch.as_str(), start.commit),
        ("main", fixture.tip("main"))
    );
}

#[test]
fn work_that_is_not_on_main_is_where_the_session_goes_on() {
    let fixture = Fixture::new();
    fixture.worked();
    write_and_commit(&fixture.project, "other.txt");

    assert_eq!(fixture.start(), fixture.branch());
}

#[test]
fn a_merged_session_goes_on_from_main_with_or_without_its_checkout() {
    for completed in [false, true] {
        let fixture = Fixture::new();
        let session = fixture.worked();
        fixture.merge();
        if completed {
            fixture.remove_checkout(&session);
        }

        assert_eq!(fixture.start(), "main");

        assert_eq!(session.join("later.txt").exists(), !completed);
    }
}

#[test]
fn a_merged_branch_the_user_checked_out_is_not_moved() {
    let fixture = Fixture::new();
    let session = fixture.worked();
    fixture.merge();
    fixture.remove_checkout(&session);
    let own = fixture.directory.path().join("own");
    let branch = fixture.branch();
    let add = ["worktree", "add", "-q", &own.to_string_lossy(), &branch];
    git::ok(&fixture.project, &add).unwrap();

    assert_eq!(fixture.start(), branch);

    assert!(!own.join("later.txt").exists());
}
