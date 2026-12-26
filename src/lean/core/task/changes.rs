//! How much each writer of a session changed so far, counted on the side for
//! whoever looks at it.

use crate::lean::store::ChangeBasis;
use crate::lean::*;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// The least time between two counts of a session. A count of large checkouts
/// is followed by a rest several times as long, so that it never becomes the
/// main work of the machine.
const PAUSE: Duration = Duration::from_secs(5);
const REST: u32 = 10;

#[derive(Default)]
struct Session {
    /// The last count of each task and what it was taken of.
    counted: HashMap<String, (ChangeBasis, git::ChangeStat)>,
    count: Option<std::thread::JoinHandle<()>>,
    due: Option<Instant>,
}

/// The counts of the sessions somebody looks at.
#[derive(Default)]
pub(in crate::lean) struct ChangeStats {
    sessions: Mutex<HashMap<String, Session>>,
}

impl ChangeStats {
    fn sessions(&self) -> std::sync::MutexGuard<'_, HashMap<String, Session>> {
        self.sessions
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }
}

impl Core {
    /// The latest counts of the newest plan, by the id of the task. The caller
    /// never waits: a count that is due runs on its own and is there later.
    pub(in crate::lean) fn change_stats(
        self: &Arc<Self>,
        conversation: &str,
    ) -> HashMap<String, git::ChangeStat> {
        let mut sessions = self.changes.sessions();
        let session = sessions.entry(conversation.to_owned()).or_default();
        let counting = session
            .count
            .as_ref()
            .is_some_and(|count| !count.is_finished());
        if !counting && session.due.is_none_or(|due| due <= Instant::now()) {
            let (core, conversation) = (self.clone(), conversation.to_owned());
            session.count = Some(std::thread::spawn(move || {
                core.count_changes(&conversation);
            }));
        }
        let counted = session.counted.iter();
        counted
            .map(|(task, (_, stat))| (task.clone(), *stat))
            .collect()
    }

    fn count_changes(&self, conversation: &str) {
        let started = Instant::now();
        let bases = self.store.change_bases(conversation);
        let known = self.changes.sessions().get(conversation).map_or_else(
            HashMap::new,
            // The others go on seeing them while this counts.
            |session| session.counted.clone(),
        );
        let counted = match bases {
            Ok(bases) => bases
                .into_iter()
                .filter_map(|basis| {
                    let known = known.get(&basis.task);
                    // Only somebody at work changes more without a new basis.
                    let settled = known.filter(|(of, _)| *of == basis && basis.settled());
                    let stat = match settled {
                        Some((_, stat)) => *stat,
                        // A checkout may go away meanwhile: keep what is known.
                        None => self
                            .change_stat(conversation, &basis)
                            .ok()
                            .or(known.map(|(_, stat)| *stat))?,
                    };
                    Some((basis.task.clone(), (basis, stat)))
                })
                .collect(),
            Err(_) => known,
        };
        let mut sessions = self.changes.sessions();
        let session = sessions.entry(conversation.to_owned()).or_default();
        session.counted = counted;
        session.due = Some(Instant::now() + PAUSE.max(started.elapsed() * REST));
    }

    fn change_stat(&self, conversation: &str, basis: &ChangeBasis) -> Result<git::ChangeStat> {
        let task = self.store.task_by_id(&basis.task)?;
        let task = task.ok_or_else(|| Error::Invalid("the task is gone".into()))?;
        let (directory, base, result) = self.change(conversation, &task)?;
        let result = result.or_else(|| task.result.filter(|_| basis.settled()));
        git::change_stat(&directory, &base, result.as_deref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::core::worktree::paths::worktree_path;

    #[test]
    fn a_change_is_counted_while_it_grows_and_stays_once_it_is_handed_in() {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path().join("project");
        std::fs::create_dir(&project).unwrap();
        git::ok(&project, &["init", "--quiet", "-b", "main"]).unwrap();
        std::fs::write(project.join("a.txt"), "one\ntwo\n").unwrap();
        let base = git::commit_all(&project, git::CommitPurpose::TestFixture).unwrap();
        let state = directory.path().join("state");
        let config = Config::from_toml(include_str!("../../../../examples/antislop.toml")).unwrap();
        let core = Core::open(&state, config).unwrap();
        let store = &core.store;
        let conversation = store.create_conversation(project.to_str().unwrap());
        let conversation = conversation.unwrap().id;
        let planned = ["change", "later"].map(|id| {
            json!({"id": id, "title": "Change a file", "goal": "Change it",
                "kind": "implementation", "change_kind": "code",
                "acceptance_criteria": [{"id": "C1", "text": "It is changed"}]})
        });
        let mut task = store.add_plan(&conversation, &planned).unwrap().remove(0);
        task.base = Some(base.clone());
        task.status = status::WORKING.into();
        store.update_task(&task).unwrap();
        let checkout = worktree_path(&state, &task).unwrap();
        git::add_worktree(&project, &checkout, "antislop/change", &base).unwrap();
        let stat = |files, added, removed| {
            let stat = git::ChangeStat {
                files,
                added,
                removed,
            };
            HashMap::from([(task.id.clone(), stat)])
        };

        // The first look starts a count and does not wait for it.
        assert!(core.change_stats(&conversation).is_empty());
        let count = {
            let mut sessions = core.changes.sessions();
            sessions.get_mut(&conversation).unwrap().count.take()
        };
        count.unwrap().join().unwrap();
        assert_eq!(core.change_stats(&conversation), stat(0, 0, 0));
        let started = core.changes.sessions()[&conversation].count.is_some();
        assert!(!started, "another count so soon");

        std::fs::write(checkout.join("a.txt"), "one\n").unwrap();
        std::fs::write(checkout.join("new.txt"), "a\nb\nc\n").unwrap();
        core.count_changes(&conversation);
        assert_eq!(core.change_stats(&conversation), stat(2, 3, 1));

        let result = git::commit_all(&checkout, git::CommitPurpose::TaskResult).unwrap();
        task.result = Some(result);
        task.status = status::REVIEWING.into();
        core.store.update_task(&task).unwrap();
        // What lies around by now is no part of the result.
        std::fs::write(checkout.join("leftover.txt"), "x\n").unwrap();
        core.count_changes(&conversation);
        assert_eq!(core.change_stats(&conversation), stat(2, 3, 1));
        git::remove_worktree_keep_branch(&project, &checkout).unwrap();
        task.status = status::APPROVED.into();
        core.store.update_task(&task).unwrap();
        core.count_changes(&conversation);
        assert_eq!(core.change_stats(&conversation), stat(2, 3, 1));
    }
}
