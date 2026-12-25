use super::*;

pub(super) struct Records {
    pub(super) sources: Vec<PathBuf>,
    pub(super) to: PathBuf,
}

impl Records {
    pub(super) fn source(&self) -> Result<Option<&Path>> {
        if let Some(root) = self.to.parent() {
            refuse_symlink(root)?;
        }
        let mut found = None;
        for source in &self.sources {
            if !present(source)? {
                continue;
            }
            refuse_symlink(source)?;
            require(
                found.replace(source.as_path()).is_none(),
                &format!("{} has a second copy", source.display()),
            )?;
        }
        if found.is_some() {
            require(!present(&self.to)?, &occupied(&self.to))?;
        }
        Ok(found)
    }

    pub(super) fn already_renamed(&self) -> Result<bool> {
        for source in &self.sources {
            if present(source)? {
                return Ok(false);
            }
        }
        present(&self.to)
    }
}

impl Migration<'_> {
    pub(super) fn records(&self, pending: &PendingName) -> Option<Records> {
        let (root, sources) = if pending.namespace == Namespace::Plan {
            let root = self.state.join("plan-bases");
            let source = root.join(&pending.name);
            (root, vec![source])
        } else {
            let Some(CheckoutIdentity::Task { task, .. }) =
                CheckoutIdentity::decode(&pending.identity)
            else {
                return None;
            };
            let root = self.state.join("task-state");
            let mut sources = vec![root.join(&pending.name)];
            if let Ok(id) = task_path_component(&task)
                && id != pending.name
            {
                sources.insert(0, root.join(id));
            }
            (root, sources)
        };
        Some(Records {
            sources,
            to: root.join(&pending.target),
        })
    }
}
