use super::*;

pub(super) struct Repository {
    pub(super) root: Option<PathBuf>,
    pub(super) identity: Option<String>,
    pub(super) branches: BTreeSet<String>,
    pub(super) checked_out: BTreeMap<String, PathBuf>,
    pub(super) histories: BTreeMap<String, String>,
}

impl Repository {
    fn read(project: &Path) -> Result<Self> {
        let project = project.canonicalize().map_err(|error| {
            Error::Invalid(format!(
                "project {} is unavailable: {error}",
                project.display()
            ))
        })?;
        if !project
            .ancestors()
            .any(|path| path.join(".git").symlink_metadata().is_ok())
        {
            return Ok(Self {
                root: None,
                identity: None,
                branches: BTreeSet::new(),
                checked_out: BTreeMap::new(),
                histories: BTreeMap::new(),
            });
        }
        let root = git::worktree_project(&project)?.canonicalize()?;
        Ok(Self {
            identity: Some(project_identity(&root)?),
            branches: git::branches(&root, "")?.into_iter().collect(),
            checked_out: git::checked_out_branches(&root)?,
            histories: git::view_history_commits(&root)?,
            root: Some(root),
        })
    }

    pub(super) fn root(&self) -> Result<&Path> {
        self.root
            .as_deref()
            .ok_or_else(|| Error::Invalid("the project is not a Git repository".into()))
    }
}

impl Migration<'_> {
    pub(super) fn repository(&mut self, project: &str) -> Result<Rc<Repository>> {
        if let Some(repository) = self.repositories.get(project) {
            return Ok(repository.clone());
        }
        let repository = Rc::new(Repository::read(Path::new(project))?);
        self.repositories
            .insert(project.to_owned(), repository.clone());
        Ok(repository)
    }

    pub(super) fn owning_repository(
        &mut self,
        conversation: Option<&str>,
    ) -> Result<Rc<Repository>> {
        match conversation {
            Some(conversation) => {
                let project = self.store.conversation(conversation)?.project;
                self.project_repository(&project)
            }
            None => self.recorded_repository(None),
        }
    }

    pub(super) fn project_repository(&mut self, project: &str) -> Result<Rc<Repository>> {
        let unavailable = match self.repository(project) {
            Ok(repository) => return Ok(repository),
            Err(error) => error,
        };
        if present(Path::new(project))? {
            return Err(unavailable);
        }
        match self.store.repository_id(project)? {
            Some(identity) => self
                .recorded_repository(Some(&identity))
                .map_err(|_| unavailable),
            None => Err(unavailable),
        }
    }

    fn recorded_repository(&mut self, wanted: Option<&str>) -> Result<Rc<Repository>> {
        let mut unreadable = None;
        for (project, identity) in self.store.recorded_projects()? {
            if wanted.is_some_and(|wanted| wanted != identity) {
                continue;
            }
            match self.repository(&project) {
                Ok(repository) if repository.identity.as_ref() == Some(&identity) => {
                    return Ok(repository);
                }
                Ok(_) => {}
                Err(error) => unreadable = Some(error),
            }
        }
        Err(unreadable.unwrap_or_else(|| {
            Error::Invalid("no repository is recorded for this deleted session".into())
        }))
    }
}

pub(super) fn require_repository(repository: &Repository, directory: &Path) -> Result<()> {
    let shown = directory.display();
    let project = git::worktree_project(directory)
        .and_then(|project| Ok(project.canonicalize()?))
        .map_err(|error| Error::Invalid(format!("{shown} cannot be inspected: {error}")))?;
    require(
        repository.root.as_ref() == Some(&project),
        &format!("{shown} belongs to another repository"),
    )
}

pub(super) fn checked_out_branch(directory: &Path) -> Result<String> {
    git::worktree_branch(directory).map_err(|error| {
        let shown = directory.display();
        Error::Invalid(format!("{shown} has a detached HEAD or no branch: {error}"))
    })
}
