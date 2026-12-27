use super::histories::keep_history_at;
use super::*;
use std::borrow::Cow;

/// Pending checkouts, grouped by the repository their `.git` files lead to.
type Linked = BTreeMap<PathBuf, Vec<PendingRepair>>;

/// The view histories of one repository, or why they cannot be read.
type Histories = std::result::Result<BTreeMap<String, String>, String>;

impl Migration<'_> {
    pub(super) fn repair_checkouts(
        &mut self,
        reports: &mut Vec<Report>,
    ) -> std::result::Result<(), Failure> {
        for (common, repairs) in self.linked_repairs(reports)? {
            self.repair_repository(&common, &repairs, reports)?;
        }
        Ok(())
    }

    fn linked_repairs(
        &mut self,
        reports: &mut Vec<Report>,
    ) -> std::result::Result<Linked, Failure> {
        let mut linked = Linked::new();
        for repair in self.store.pending_repairs()? {
            let Some(link) = self.pending_link(&repair)? else {
                self.store.forget_repair(&repair)?;
                continue;
            };
            let why = match link {
                Link::Current(common) | Link::Former(common) => {
                    linked.entry(common).or_default().push(repair);
                    continue;
                }
                Link::Foreign(why) => Error::Invalid(why),
                Link::Unreachable => unreadable(&repair.current),
            };
            self.settle(&repair, Err(why), reports)?;
        }
        Ok(linked)
    }

    fn repair_repository(
        &mut self,
        common: &Path,
        repairs: &[PendingRepair],
        reports: &mut Vec<Report>,
    ) -> std::result::Result<(), Failure> {
        let mut failed = self.record_repository(repairs);
        let recorded = repairs
            .iter()
            .filter(|repair| !failed.contains_key(&repair.current));
        failed.extend(relink(common, recorded));
        let histories = git::view_history_commits(common).map_err(|error| error.to_string());
        for repair in repairs {
            let outcome = match failed.remove(&repair.current) {
                Some(why) => Err(Error::Invalid(why)),
                None => self.finish_relinked(repair, &histories),
            };
            self.settle(repair, outcome, reports)?;
        }
        Ok(())
    }

    /// Stored before the repair: the prune guard needs it if the repair fails. Returns why the
    /// write failed, for each checkout where it did.
    ///
    /// Git is asked from a checkout, not the common directory: it calls a damaged bare
    /// repository "not a git repository", which would give it a directory identity, not none.
    fn record_repository(&self, repairs: &[PendingRepair]) -> BTreeMap<PathBuf, String> {
        let identity = repairs
            .first()
            .and_then(|repair| project_identity(&repair.current).ok());
        let Some(identity) = identity else {
            return BTreeMap::new();
        };
        repairs
            .iter()
            .filter_map(|repair| {
                let error = self.store.set_repair_repository(repair, &identity).err()?;
                Some((repair.current.clone(), error.to_string()))
            })
            .collect()
    }

    fn finish_relinked(&self, repair: &PendingRepair, histories: &Histories) -> Result<()> {
        let PendingRepair { former, current } = repair;
        git::ok(current, &["status", "--porcelain"])?;
        let histories = histories
            .as_ref()
            .map_err(|why| Error::Invalid(why.clone()))?;
        keep_history_at(current, histories, former, current)?;
        self.store.finish_repair(repair)
    }

    /// Reports a failed repair, which stays pending, and ends the checkout's step.
    fn settle(
        &mut self,
        repair: &PendingRepair,
        outcome: Result<()>,
        reports: &mut Vec<Report>,
    ) -> std::result::Result<(), Failure> {
        if let Err(error) = outcome {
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
        self.completed_step()
    }
}

/// Asks Git with a command that runs none of the repository's programs.
fn unreadable(checkout: &Path) -> Error {
    match git::common_directory(checkout) {
        Err(error) => error,
        Ok(_) => Error::Invalid("its repository cannot be read".into()),
    }
}

fn is_current(repair: &PendingRepair) -> bool {
    matches!(examine(&repair.current, &repair.former), Link::Current(_))
}

/// Repairs the links that still name the former directory and returns Git's error for each
/// checkout it refused. Git stops at the first path it cannot write, so that one is then
/// repaired alone, for an error of its own, and the rest together without it.
fn relink<'a>(
    common: &Path,
    repairs: impl Iterator<Item = &'a PendingRepair>,
) -> BTreeMap<PathBuf, String> {
    let mut wrong: Vec<_> = repairs.filter(|repair| !is_current(repair)).collect();
    let mut refused = BTreeMap::new();
    while !wrong.is_empty() {
        repair_links(common, &wrong);
        wrong.retain(|repair| !is_current(repair));
        if wrong.is_empty() {
            break;
        }
        let first = wrong.remove(0);
        let said = repair_links(common, &[first]);
        if !is_current(first) {
            refused.insert(first.current.clone(), said);
        }
    }
    refused
}

/// Returns what Git said; its exit code does not tell which links were written.
fn repair_links(common: &Path, repairs: &[&PendingRepair]) -> String {
    let paths: Vec<_> = repairs
        .iter()
        .map(|repair| repair.current.to_string_lossy())
        .collect();
    let fixed = common.as_os_str().len();
    let said: Vec<_> = git::argument_batches(&paths, fixed, git::ARGUMENT_BUDGET)
        .into_iter()
        .map(|batch| repair_batch(common, batch))
        .collect();
    said.join("; ")
}

fn repair_batch(common: &Path, paths: &[Cow<'_, str>]) -> String {
    let mut args = vec!["worktree", "repair"];
    args.extend(paths.iter().map(|path| path.as_ref()));
    match git::entries_git(common, &args) {
        Ok(output) => format!(
            "git worktree repair: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ),
        Err(error) => error.to_string(),
    }
}
