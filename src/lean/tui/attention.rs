//! The attention queue of every connected daemon. Linked worktrees share one
//! daemon, keyed by its canonical state directory, with one cache and one
//! polling connection. A snapshot replaces the entries of every conversation
//! it covers. A failed poll, or a conversation the daemon could not read,
//! keeps the earlier entries and marks them stale; the queue then says what it
//! does not know rather than that nothing needs the user.

use crate::lean::{
    AttentionFailure, AttentionItem, AttentionKind, AttentionSnapshot, tasks::status,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::mem;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// A conversation across daemons. `daemon` is its canonical state directory.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ConversationKey {
    pub daemon: PathBuf,
    pub conversation: String,
}

impl ConversationKey {
    pub fn new(state: &Path, conversation: impl Into<String>) -> Self {
        Self {
            daemon: daemon_key(state),
            conversation: conversation.into(),
        }
    }
}

/// What occurred, carrying the daemon's identity of this occurrence.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Occurrence {
    Approval(String),
    Question(String),
    AgentQuestion(String),
    Completion(String),
    Task(String),
    Session(String),
}

impl Occurrence {
    fn of(item: &AttentionItem) -> Self {
        let identity = item.identity.clone();
        match item.kind {
            AttentionKind::Approval => Self::Approval(identity),
            AttentionKind::UserDecision
            | AttentionKind::InterviewQuestion
            | AttentionKind::ScopeConfirmation => Self::Question(identity),
            AttentionKind::AgentQuestion => Self::AgentQuestion(identity),
            AttentionKind::SessionCompletion => Self::Completion(identity),
            AttentionKind::TaskStop => Self::Task(identity),
            AttentionKind::SessionStop => Self::Session(identity),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AttentionKey {
    pub conversation: ConversationKey,
    pub occurrence: Occurrence,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AttentionRecord {
    pub key: AttentionKey,
    /// The conversation's recorded project or worktree, which need not be
    /// connected or even reachable. Opening it reports why it cannot be.
    pub owner: PathBuf,
    pub item: AttentionItem,
    /// The latest refresh did not read it; this is from an earlier one.
    pub stale: bool,
}

/// Names one gap in the queue: a whole daemon, or one of its conversations.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProblemKey {
    pub daemon: PathBuf,
    pub conversation: Option<String>,
}

/// Sessions the queue knows nothing current about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttentionProblem {
    pub key: ProblemKey,
    pub project: PathBuf,
    /// The label, or else the id, of the one conversation that was not read.
    pub session: Option<String>,
    /// The raw error; absent while the first reply is awaited.
    pub error: Option<String>,
}

/// An answer or a restart seen in a conversation's events, ahead of the poll.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Resolution {
    Approval(String),
    /// The sequence of the event that asked.
    Question(u64),
    Completion(u64),
    Task {
        plan: String,
        task: String,
    },
}

impl Resolution {
    /// What `event` settled, given the question and completion card the view
    /// showed before and after projecting it.
    pub(super) fn from_event(
        event: &Value,
        question: (Option<u64>, Option<u64>),
        completion: (Option<u64>, Option<u64>),
    ) -> impl Iterator<Item = Self> {
        let payload = &event["payload"];
        let approval = (event["kind"] == "approval_resolved")
            .then(|| payload["request"].as_str())
            .flatten()
            .map(|request| Self::Approval(request.to_owned()));
        let resumed = event["kind"] == "task"
            && [
                status::WORKING,
                status::REVIEWING,
                status::APPROVED,
                status::CANCELLED,
                status::SKIPPED,
            ]
            .iter()
            .any(|state| payload["status"] == *state);
        let task = resumed
            .then(|| event["plan_id"].as_str().zip(payload["task"].as_str()))
            .flatten()
            .map(|(plan, task)| Self::Task {
                plan: plan.to_owned(),
                task: task.to_owned(),
            });
        let gone = |(before, after): (Option<u64>, Option<u64>)| before.filter(|_| before != after);
        [
            approval,
            task,
            gone(question).map(Self::Question),
            gone(completion).map(Self::Completion),
        ]
        .into_iter()
        .flatten()
    }

    fn settles(&self, item: &AttentionItem) -> bool {
        match self {
            Self::Approval(request) => {
                item.kind == AttentionKind::Approval
                    && item.identity.strip_prefix("approval:") == Some(request)
            }
            Self::Question(asked) => {
                matches!(Occurrence::of(item), Occurrence::Question(_))
                    && item.arrival_seq == *asked
            }
            Self::Completion(seq) => {
                item.kind == AttentionKind::SessionCompletion && item.arrival_seq == *seq
            }
            Self::Task { plan, task } => {
                item.kind == AttentionKind::TaskStop
                    && item.plan.as_ref() == Some(plan)
                    && item.task.as_ref() == Some(task)
            }
        }
    }
}

/// Proof that an occurrence ended at `seq`, kept until a snapshot covers it.
struct Evidence {
    conversation: String,
    resolution: Resolution,
    seq: u64,
}

impl Evidence {
    /// A later occurrence, such as a re-stop, is not the one that ended.
    fn settles(&self, item: &AttentionItem) -> bool {
        item.conversation == self.conversation
            && item.arrival_seq < self.seq
            && self.resolution.settles(item)
    }
}

/// Which connection polls a daemon, shared with the project pollers.
pub(super) struct DaemonScope {
    pub(super) daemon: PathBuf,
    /// The polling connection's project and the generation of that choice.
    representative: Mutex<(PathBuf, u64)>,
    serial: AtomicU64,
}

impl DaemonScope {
    /// The generation and serial of a poll `project` should now make, if it is
    /// the one polling. It takes over when the polling worktree is gone.
    pub(super) fn poll_turn(&self, project: &Path) -> Option<(u64, u64)> {
        let mut representative = self
            .representative
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if representative.0 != project && !representative.0.is_dir() && project.is_dir() {
            *representative = (project.to_owned(), representative.1 + 1);
        }
        (representative.0 == project).then(|| {
            (
                representative.1,
                self.serial.fetch_add(1, Ordering::Relaxed) + 1,
            )
        })
    }

    /// The polling connection's project, which names the daemon to the user.
    fn project(&self) -> PathBuf {
        self.representative
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .0
            .clone()
    }

    fn generation(&self) -> u64 {
        self.representative
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .1
    }
}

/// A conversation the last snapshot could not read.
struct Unread {
    failure: AttentionFailure,
    /// The watermark of the last snapshot that did read it.
    read_up_to: u64,
}

struct Daemon {
    scope: Arc<DaemonScope>,
    serial: u64,
    watermark: u64,
    /// Why the latest poll failed.
    error: Option<String>,
    /// Whether a snapshot has ever arrived.
    answered: bool,
    unread: Vec<Unread>,
    /// In the daemon's arrival order.
    items: Vec<AttentionItem>,
    resolved: Vec<Evidence>,
    deleted: BTreeSet<String>,
}

impl Daemon {
    fn unread(&self, conversation: &str) -> Option<&Unread> {
        self.unread
            .iter()
            .find(|unread| unread.failure.conversation == conversation)
    }

    /// The watermark up to which the entries of `conversation` are current.
    fn read_up_to(&self, conversation: &str) -> u64 {
        self.unread(conversation)
            .map_or(self.watermark, |unread| unread.read_up_to)
    }

    /// Why the entries of `conversation` are stale, if they are.
    fn stale(&self, conversation: &str) -> Option<&str> {
        self.error.as_deref().or_else(|| {
            self.unread(conversation)
                .map(|unread| unread.failure.error.as_str())
        })
    }
}

#[derive(Default)]
pub struct AttentionQueue {
    daemons: BTreeMap<PathBuf, Daemon>,
}

/// The identity of the daemon serving `state`.
pub fn daemon_key(state: &Path) -> PathBuf {
    state.canonicalize().unwrap_or_else(|_| state.to_owned())
}

impl AttentionQueue {
    /// Joins `project`'s connection to the daemon of `state`; the first one
    /// polls for all of them.
    pub(super) fn register(&mut self, state: &Path, project: &Path) -> Arc<DaemonScope> {
        let daemon = daemon_key(state);
        self.daemons
            .entry(daemon.clone())
            .or_insert_with(|| Daemon {
                scope: Arc::new(DaemonScope {
                    daemon,
                    representative: Mutex::new((project.to_owned(), 1)),
                    serial: AtomicU64::new(0),
                }),
                serial: 0,
                watermark: 0,
                error: None,
                answered: false,
                unread: Vec::new(),
                items: Vec::new(),
                resolved: Vec::new(),
                deleted: BTreeSet::new(),
            })
            .scope
            .clone()
    }

    /// Applies one poll's reply, unless a newer poll or choice of connection
    /// has already overtaken it.
    pub(super) fn apply(
        &mut self,
        daemon: &Path,
        generation: u64,
        serial: u64,
        reply: Result<Value, String>,
    ) {
        let Some(daemon) = self.daemons.get_mut(daemon) else {
            return;
        };
        if generation != daemon.scope.generation() || serial <= daemon.serial {
            return;
        }
        daemon.serial = serial;
        let snapshot = reply.and_then(|value| {
            serde_json::from_value::<AttentionSnapshot>(value)
                .map_err(|error| format!("invalid attention snapshot: {error}"))
        });
        let snapshot = match snapshot {
            Ok(snapshot) if snapshot.complete || !snapshot.failures.is_empty() => snapshot,
            Ok(_) => {
                daemon.error = Some("incomplete attention snapshot".into());
                return;
            }
            Err(error) => {
                daemon.error = Some(error);
                return;
            }
        };
        if snapshot.watermark < daemon.watermark {
            return;
        }
        daemon.unread = snapshot
            .failures
            .into_iter()
            .filter(|failure| !daemon.deleted.contains(&failure.conversation))
            .map(|failure| Unread {
                read_up_to: daemon.read_up_to(&failure.conversation),
                failure,
            })
            .collect();
        daemon.watermark = snapshot.watermark;
        daemon.error = None;
        daemon.answered = true;
        daemon
            .resolved
            .retain(|evidence| evidence.seq > snapshot.watermark);
        let mut items = mem::take(&mut daemon.items);
        items.retain(|item| daemon.unread(&item.conversation).is_some());
        items.extend(
            snapshot
                .items
                .into_iter()
                .filter(|item| daemon.unread(&item.conversation).is_none()),
        );
        let mut seen = BTreeSet::new();
        daemon.items = items;
        daemon.items.retain(|item| {
            !daemon.deleted.contains(&item.conversation)
                && !daemon.resolved.iter().any(|known| known.settles(item))
                && seen.insert((item.conversation.clone(), Occurrence::of(item)))
        });
        daemon
            .items
            .sort_by(|a, b| a.arrival_order().cmp(&b.arrival_order()));
    }

    /// Drops what an event at `seq` settled, and keeps older replies from
    /// bringing it back.
    pub(super) fn resolve(
        &mut self,
        daemon: &Path,
        conversation: &str,
        resolution: Resolution,
        seq: u64,
    ) {
        let Some(daemon) = self.daemons.get_mut(daemon) else {
            return;
        };
        if seq <= daemon.read_up_to(conversation) {
            return;
        }
        let evidence = Evidence {
            conversation: conversation.to_owned(),
            resolution,
            seq,
        };
        daemon.items.retain(|item| !evidence.settles(item));
        daemon.resolved.push(evidence);
    }

    pub(super) fn forget(&mut self, key: &ConversationKey) {
        if let Some(daemon) = self.daemons.get_mut(&key.daemon) {
            daemon
                .items
                .retain(|item| item.conversation != key.conversation);
            daemon
                .unread
                .retain(|unread| unread.failure.conversation != key.conversation);
            daemon.deleted.insert(key.conversation.clone());
        }
    }

    /// How many entries [`Self::records`] lists.
    pub fn count(&self) -> usize {
        self.daemons.values().map(|daemon| daemon.items.len()).sum()
    }

    /// Every entry once: each daemon's in its arrival order, the daemons
    /// merged by the time their next entry arrived.
    pub fn records(&self) -> Vec<AttentionRecord> {
        let mut heads: Vec<_> = self
            .daemons
            .iter()
            .map(|(key, daemon)| (key, daemon, daemon.items.iter().peekable()))
            .collect();
        let mut records = Vec::new();
        loop {
            let next = heads
                .iter_mut()
                .enumerate()
                .filter_map(|(index, (key, _, items))| {
                    items.peek().map(|item| {
                        (
                            (item.created_ms, *key, &item.conversation, &item.identity),
                            index,
                        )
                    })
                })
                .min()
                .map(|(_, index)| index);
            let Some(index) = next else {
                return records;
            };
            let (key, daemon, items) = &mut heads[index];
            records.extend(items.next().map(|item| record(key, daemon, item)));
        }
    }

    pub(super) fn items_of<'a>(
        &'a self,
        key: &'a ConversationKey,
    ) -> impl Iterator<Item = &'a AttentionItem> {
        self.daemons
            .get(&key.daemon)
            .into_iter()
            .flat_map(|daemon| &daemon.items)
            .filter(|item| item.conversation == key.conversation)
    }

    pub fn get(&self, key: &AttentionKey) -> Option<AttentionRecord> {
        let daemon = self.daemons.get(&key.conversation.daemon)?;
        daemon
            .items
            .iter()
            .find(|item| {
                item.conversation == key.conversation.conversation
                    && Occurrence::of(item) == key.occurrence
            })
            .map(|item| record(&key.conversation.daemon, daemon, item))
    }

    /// The recorded project of a conversation that has an entry.
    pub fn owner<'a>(&'a self, key: &'a ConversationKey) -> Option<&'a Path> {
        self.items_of(key)
            .next()
            .map(|item| Path::new(&item.project))
    }

    /// Why the conversation's entries are stale, if they are.
    pub fn stale(&self, key: &ConversationKey) -> Option<&str> {
        self.daemons.get(&key.daemon)?.stale(&key.conversation)
    }

    /// What the queue does not know, each daemon's own gap before those of
    /// its conversations.
    pub fn problems(&self) -> Vec<AttentionProblem> {
        let mut problems = Vec::new();
        for (key, daemon) in &self.daemons {
            let problem =
                |conversation, project, session, error: Option<&String>| AttentionProblem {
                    key: ProblemKey {
                        daemon: key.clone(),
                        conversation,
                    },
                    project,
                    session,
                    error: error.cloned(),
                };
            if daemon.error.is_some() || !daemon.answered {
                let project = daemon.scope.project();
                problems.push(problem(None, project, None, daemon.error.as_ref()));
            }
            problems.extend(daemon.unread.iter().map(|unread| {
                let failure = &unread.failure;
                let session = failure
                    .label
                    .as_ref()
                    .filter(|label| !label.trim().is_empty())
                    .unwrap_or(&failure.conversation);
                problem(
                    Some(failure.conversation.clone()),
                    PathBuf::from(&failure.project),
                    Some(session.clone()),
                    Some(&failure.error),
                )
            }));
        }
        problems
    }

    fn failed(&self) -> bool {
        self.daemons
            .values()
            .any(|daemon| daemon.error.is_some() || !daemon.unread.is_empty())
    }

    /// Whether there is any problem, so the count may not be the whole story.
    pub(super) fn uncertain(&self) -> bool {
        self.failed() || self.daemons.values().any(|daemon| !daemon.answered)
    }

    /// Whether the badge has nothing to report.
    pub(super) fn quiet(&self) -> bool {
        self.count() == 0 && !self.uncertain()
    }

    /// What follows the name of the queue in the badge and the list title:
    /// the count of entries, marked when it may not be the whole story.
    pub(super) fn mark(&self, wide: bool) -> String {
        let count = self.count();
        if !self.uncertain() {
            return count.to_string();
        }
        match (wide, count) {
            (true, 0) if self.failed() => "unavailable".into(),
            (true, 0) => "checking".into(),
            (true, _) => format!("{count} (stale)"),
            (false, 0) => "?".into(),
            (false, _) => format!("{count}?"),
        }
    }
}

fn record(key: &Path, daemon: &Daemon, item: &AttentionItem) -> AttentionRecord {
    AttentionRecord {
        key: AttentionKey {
            conversation: ConversationKey {
                daemon: key.to_owned(),
                conversation: item.conversation.clone(),
            },
            occurrence: Occurrence::of(item),
        },
        owner: PathBuf::from(&item.project),
        item: item.clone(),
        stale: daemon.stale(&item.conversation).is_some(),
    }
}

#[cfg(test)]
#[path = "tests/attention.rs"]
mod tests;
