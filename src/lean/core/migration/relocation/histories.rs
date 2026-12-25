use super::*;

pub(super) fn keep_history_at(
    project: &Path,
    histories: &BTreeMap<String, String>,
    former: &Path,
    current: &Path,
) -> Result<()> {
    if let Some(commit) = histories.get(&git::view_snapshot_ref(former))
        && !histories.contains_key(&git::view_snapshot_ref(current))
    {
        git::keep_view_history(project, current, commit)?;
    }
    Ok(())
}

impl Migration<'_> {
    pub(super) fn copy_view_histories(&mut self, former: &Path) -> Result<()> {
        let names = self.view_names()?;
        let mut projects: BTreeSet<String> =
            self.store.conversation_projects()?.into_iter().collect();
        projects.extend(self.store.recorded_projects()?.into_keys());
        let mut failed = None;
        for project in projects {
            if let Err(error) = self.copy_project_histories(&project, former, &names)
                && !matches!(present(Path::new(&project)), Ok(false))
            {
                failed = Some(Error::Invalid(format!(
                    "the view histories of {project} could not be copied: {error}"
                )));
            }
        }
        self.repositories.clear();
        failed.map_or(Ok(()), Err)
    }

    fn view_names(&self) -> Result<BTreeSet<String>> {
        let directory = self.state.join("worktrees");
        let mut names: BTreeSet<String> = self.store.checkout_names()?.into_iter().collect();
        names.extend(
            entries(&directory)?
                .into_iter()
                .filter_map(|name| name.into_string().ok()),
        );
        for (_, cwd) in self.store.run_directories()? {
            if cwd.parent() == Some(directory.as_path())
                && let Some(name) = cwd.file_name().and_then(|name| name.to_str())
            {
                names.insert(name.to_owned());
            }
        }
        Ok(names)
    }

    fn copy_project_histories(
        &mut self,
        project: &str,
        former: &Path,
        names: &BTreeSet<String>,
    ) -> Result<()> {
        let repository = self.project_repository(project)?;
        let Some(root) = &repository.root else {
            return Ok(());
        };
        let directory = self.state.join("worktrees");
        let branches = branch_checkout_names(&repository.branches);
        for name in names.iter().map(String::as_str).chain(branches) {
            keep_history_at(
                root,
                &repository.histories,
                &former.join("worktrees").join(name),
                &directory.join(name),
            )?;
        }
        Ok(())
    }
}
