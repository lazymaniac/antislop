use super::*;
use crate::lean::paths::{RENAMED_FROM, relocate, sync_directory, write_synced};
use crate::lean::store::runtime_moves::{PendingRepair, Relocation};
use std::ffi::OsString;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStringExt;

mod histories;
mod link;
use histories::keep_history_at;
use link::{Link, examine};

const CHECKOUTS: [&str; 3] = ["worktrees", "session-worktrees", "session-merges"];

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
        let mut repairs = Vec::new();
        for directory in CHECKOUTS {
            let root = self.state.join(directory);
            if fs::symlink_metadata(&root).is_ok_and(|metadata| !metadata.is_dir()) {
                reports.push(self.untouched(&root, "it is not a real directory"));
                continue;
            }
            for name in entries(&root)? {
                let path = root.join(&name);
                match examine(&path, &former.join(directory).join(&name)) {
                    Link::Current => {}
                    Link::Former(_) => {
                        let repository = project_identity(&path).ok();
                        repairs.push((path, repository));
                    }
                    Link::Unreachable => repairs.push((path, None)),
                    Link::Foreign(why) => reports.push(self.untouched(&path, &why)),
                }
            }
        }
        let scratch = self.state.join("task-state");
        let moved: Vec<_> = entries(&scratch)?
            .into_iter()
            .map(|name| scratch.join(name))
            .collect();
        self.store.record_relocation(&Relocation {
            former,
            current: self.state,
            repairs: &repairs,
            moved: &moved,
        })
    }

    fn repair_checkouts(&mut self, reports: &mut Vec<Report>) -> std::result::Result<(), Failure> {
        for repair in self.store.pending_repairs()? {
            if removed(&repair.current) {
                self.store.forget_repair(&repair)?;
                continue;
            }
            if let Err(error) = self.repair(&repair) {
                let path = repair.current.display();
                reports.push(Report {
                    conversation: self.checkout_conversation(&repair.current),
                    text: format!(
                        "{path} still needs its Git link repaired: {error}. It is retried at \
                         every start, and kept from pruning and cleanup until then. To clear \
                         this, restore its repository, or remove {path} if its work is no \
                         longer needed; antislop never removes it"
                    ),
                });
            }
            self.completed_step()?;
        }
        Ok(())
    }

    fn repair(&self, repair: &PendingRepair) -> Result<()> {
        let PendingRepair { former, current } = repair;
        match examine(current, former) {
            Link::Current => {}
            Link::Foreign(why) => return Err(Error::Invalid(why)),
            Link::Unreachable => {
                git::ok(current, &["status", "--porcelain"])?;
                return Err(Error::Invalid("its repository cannot be read".into()));
            }
            Link::Former(common) => {
                if let Ok(repository) = project_identity(current) {
                    self.store.set_repair_repository(repair, &repository)?;
                }
                let path = current.to_string_lossy();
                let output = git::git(&common, &["worktree", "repair", &path])?;
                require(
                    matches!(examine(current, former), Link::Current),
                    &format!(
                        "git worktree repair: {}",
                        String::from_utf8_lossy(&output.stderr).trim()
                    ),
                )?;
            }
        }
        git::ok(current, &["status", "--porcelain"])?;
        keep_history_at(
            current,
            &git::view_history_commits(current)?,
            former,
            current,
        )?;
        self.store.finish_repair(repair)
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
