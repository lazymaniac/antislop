use super::*;
use crate::lean::paths::{RENAMED_FROM, relocate, sync_directory, write_synced};
use crate::lean::store::runtime_moves::{PendingRepair, Relocation};
use std::ffi::OsString;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStringExt;

mod histories;
pub(in crate::lean) mod link;
mod owner;
mod repair;
use link::{Link, examine};

const CHECKOUTS: [&str; 3] = ["worktrees", "session-worktrees", "session-merges"];
/// The one checkout in `verification`, which also holds the check logs.
pub(in crate::lean) const BASELINE: &str = "verification/baseline";

fn entries(directory: &Path) -> Result<Vec<OsString>> {
    let listed = match fs::read_dir(directory) {
        Ok(listed) => listed,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut names = Vec::new();
    for entry in listed {
        let name = entry?.file_name();
        if !name.as_encoded_bytes().starts_with(b".") {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

fn removed(directory: &Path) -> bool {
    matches!(present(directory), Ok(false))
        && directory
            .parent()
            .is_some_and(|parent| matches!(present(parent), Ok(true)))
}

/// Whether something other than a directory, such as a symlink, is at `path`.
fn not_a_directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| !metadata.is_dir())
}

impl Migration<'_> {
    pub(super) fn relocate(
        &mut self,
        reports: &mut Vec<Report>,
    ) -> std::result::Result<(), Failure> {
        let former = self.former_state()?;
        if let Some(former) = &former {
            self.record_repairs(former, reports)?;
            self.completed_step()?;
        }
        self.repair_checkouts(reports)?;
        let Some(former) = former else {
            return Ok(());
        };
        let records = self.move_session_records(&former, reports);
        self.completed_step()?;
        let histories = self.copy_view_histories(&former);
        self.completed_step()?;
        let finished = records.and(histories).and_then(|()| {
            fs::remove_file(self.state.join(RENAMED_FROM))?;
            sync_directory(self.state)
        });
        if let Err(error) = finished {
            reports.push(self.relocation_failure(&error));
        }
        Ok(())
    }

    pub(super) fn relocation_failure(&self, error: &Error) -> Report {
        Report {
            conversation: self.latest_conversation(),
            text: format!(
                "could not finish repairing the renamed project state directory: {error}; \
                 the next start retries"
            ),
        }
    }

    fn former_state(&self) -> Result<Option<PathBuf>> {
        let former = match fs::read(self.state.join(RENAMED_FROM)) {
            Ok(bytes) => PathBuf::from(OsString::from_vec(bytes)),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        Ok((former.is_absolute() && former != self.state).then_some(former))
    }

    fn record_repairs(&mut self, former: &Path, reports: &mut Vec<Report>) -> Result<()> {
        let repairs = self.checkouts_to_repair(former, reports)?;
        let scratch = self.state.join("task-state");
        // The state directory's own row leads the deletion of a session to the
        // view histories below former ones, also of views without a checkout.
        let mut moved = vec![self.state.to_path_buf()];
        moved.extend(
            entries(&scratch)?
                .into_iter()
                .map(|name| scratch.join(name)),
        );
        self.store.record_relocation(&Relocation {
            former,
            current: self.state,
            repairs: &repairs,
            moved: &moved,
        })
    }

    fn checkouts_to_repair(
        &self,
        former: &Path,
        reports: &mut Vec<Report>,
    ) -> Result<Vec<PathBuf>> {
        let mut repairs = Vec::new();
        for directory in CHECKOUTS {
            let root = self.state.join(directory);
            if not_a_directory(&root) {
                reports.push(self.untouched(&root, "it is not a real directory"));
                continue;
            }
            for name in entries(&root)? {
                let path = root.join(&name);
                match self.examine_own(&path, &former.join(directory).join(&name))? {
                    Link::Current(_) => {}
                    Link::Former(_) | Link::Unreachable => repairs.push(path),
                    Link::Foreign(why) => reports.push(self.untouched(&path, &why)),
                }
            }
        }
        repairs.extend(self.baseline_repair(former)?);
        Ok(repairs)
    }

    /// The baseline, if its link needs repair. Nothing else about it is
    /// reported: the next check recreates it or says why it cannot.
    fn baseline_repair(&self, former: &Path) -> Result<Option<PathBuf>> {
        let path = self.state.join(BASELINE);
        if path.parent().is_some_and(not_a_directory) {
            return Ok(None);
        }
        let link = self.examine_own(&path, &former.join(BASELINE))?;
        Ok(matches!(link, Link::Former(_) | Link::Unreachable).then_some(path))
    }

    /// Where a pending checkout's `.git` file leads; none once it is removed.
    fn pending_link(&self, repair: &PendingRepair) -> Result<Option<Link>> {
        let checkout = &repair.current;
        if *checkout == self.state.join(BASELINE)
            && let Some(directory) = checkout.parent()
        {
            if not_a_directory(directory) {
                let why = format!("{} is not a real directory", directory.display());
                return Ok(Some(Link::Foreign(why)));
            }
            // The user may delete `verification` as a whole.
            if matches!(present(directory), Ok(false)) {
                return Ok(None);
            }
        }
        (!removed(checkout))
            .then(|| self.examine_own(checkout, &repair.former))
            .transpose()
    }

    fn move_session_records(&self, former: &Path, reports: &mut Vec<Report>) -> Result<()> {
        let directory = self.state.join("session-branches");
        for name in entries(&directory)? {
            let path = directory.join(&name);
            let text = fs::read(&path)?;
            let mut record: serde_json::Value = match serde_json::from_slice(&text) {
                Ok(record) => record,
                Err(error) => {
                    reports.push(self.untouched(&path, &error.to_string()));
                    continue;
                }
            };
            let Some(worktree) = record["worktree"]
                .as_str()
                .and_then(|worktree| relocate(Path::new(worktree), former, self.state))
            else {
                continue;
            };
            record["worktree"] = serde_json::to_value(worktree)?;
            let name = name.to_string_lossy();
            write_synced(&directory, &name, &serde_json::to_vec(&record)?)?;
        }
        if present(&directory)? {
            sync_directory(&directory)?;
        }
        Ok(())
    }

    fn untouched(&self, path: &Path, why: &str) -> Report {
        Report {
            conversation: self.checkout_conversation(path),
            text: format!("left {} untouched: {why}", path.display()),
        }
    }

    fn latest_conversation(&self) -> Option<String> {
        self.store
            .conversations()
            .ok()?
            .into_iter()
            .next()
            .map(|conversation| conversation.id)
    }

    fn checkout_conversation(&self, checkout: &Path) -> Option<String> {
        let name = checkout.file_name()?.to_str()?;
        if let Some(conversation) = self.session_of_directory(name) {
            return Some(conversation);
        }
        let owner = self
            .store
            .runtime_name_owner(Namespace::Checkout, name)
            .ok()
            .flatten()
            .and_then(|owner| {
                self.owner(&PendingName {
                    namespace: Namespace::Checkout,
                    identity: owner.identity,
                    name: owner.name.clone(),
                    target: owner.name,
                })
                .ok()
                .flatten()
            });
        owner.or_else(|| self.latest_conversation())
    }

    pub(super) fn waits_for_repair(&self, resource: &Resource) -> bool {
        let pending = match resource {
            Resource::Name(pending) => pending,
            Resource::Session(conversation) => return self.session_waits_for_repair(conversation),
        };
        let directory = self.state.join("worktrees");
        pending.namespace == Namespace::Checkout
            && [&pending.name, &pending.target]
                .into_iter()
                .any(|name| self.store.repair_pending(&directory.join(name)))
    }
}
