use super::*;
use std::path::Component;

pub(in crate::lean) enum Link {
    Current(PathBuf),
    Former(PathBuf),
    Unreachable,
    Foreign(String),
}

type Examined<T> = std::result::Result<T, Link>;

/// Where a checkout's `.git` file leads.
pub(in crate::lean) struct Entry {
    pub repository: PathBuf,
    /// The checkout's directory below `worktrees` in the repository.
    pub admin: PathBuf,
}

fn foreign<T>(why: impl Into<String>) -> Examined<T> {
    Err(Link::Foreign(why.into()))
}

/// The reason to leave a checkout alone whose `.git` file leads to `directory`.
pub(in crate::lean) fn leads_elsewhere(directory: &Path) -> String {
    format!(
        "its .git file leads to {}, which is not part of this project's repository",
        directory.display()
    )
}

pub(super) fn examine(checkout: &Path, former: &Path) -> Link {
    linked(checkout, former).unwrap_or_else(|link| link)
}

fn linked(checkout: &Path, former: &Path) -> Examined<Link> {
    let Entry { repository, admin } = entry_of(checkout)?;
    if !repository.join("HEAD").is_file() {
        return Err(Link::Unreachable);
    }
    let registered = registered_checkout(&admin)?;
    if registered == checkout.join(".git") {
        Ok(Link::Current(repository))
    } else if registered == former.join(".git") {
        Ok(Link::Former(repository))
    } else {
        foreign(format!(
            "Git registers its worktree at {}",
            registered.display()
        ))
    }
}

pub(in crate::lean) fn entry_of(checkout: &Path) -> Examined<Entry> {
    require_directory(checkout)?;
    let admin = resolve(checkout, &git_directory(&checkout.join(".git"))?);
    let Some(repository) = admin
        .parent()
        .filter(|directory| directory.ends_with("worktrees"))
        .and_then(Path::parent)
        .map(Path::to_path_buf)
    else {
        return foreign("its .git file does not lead to a linked worktree");
    };
    Ok(Entry { repository, admin })
}

pub(in crate::lean) fn require_directory(checkout: &Path) -> Examined<()> {
    match fs::symlink_metadata(checkout) {
        Err(error) => foreign(error.to_string()),
        Ok(metadata) if metadata.file_type().is_symlink() => foreign("it is a symlink"),
        Ok(metadata) if !metadata.is_dir() => foreign("it is not a directory"),
        Ok(_) => Ok(()),
    }
}

fn git_directory(dot_git: &Path) -> Examined<String> {
    match fs::symlink_metadata(dot_git) {
        Ok(metadata) if metadata.is_file() => {}
        Err(error) if error.kind() == ErrorKind::PermissionDenied => {
            return Err(Link::Unreachable);
        }
        _ => return foreign("it has no .git file"),
    }
    let text = match fs::read_to_string(dot_git) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::InvalidData => String::new(),
        Err(_) => return Err(Link::Unreachable),
    };
    // Git keeps other trailing white space as part of the path.
    match text.trim_end_matches(['\n', '\r']).strip_prefix("gitdir: ") {
        Some(directory) => Ok(directory.to_owned()),
        None => foreign("its .git file is broken"),
    }
}

/// What Git would use for a checkout, as real paths.
pub(super) struct GitUse {
    /// The directory its `.git` file names.
    pub directory: PathBuf,
    /// The repository that directory's `commondir` file names, else the directory.
    pub repository: PathBuf,
}

impl GitUse {
    /// Git also reads configuration from `directory`, so one outside the
    /// repository's own entries could bring programs of its own.
    pub(super) fn keeps_to_its_repository(&self) -> bool {
        let entries = self.repository.join("worktrees").canonicalize();
        self.directory == self.repository
            || entries.is_ok_and(|entries| self.directory.parent() == Some(&entries))
    }
}

/// Read from files alone; none if the link or the repository is missing,
/// unreadable or damaged.
pub(super) fn used_by_git(checkout: &Path) -> Option<GitUse> {
    require_directory(checkout).ok()?;
    let named = git_directory(&checkout.join(".git")).ok()?;
    // Not `resolve`: like Git, this follows a symlink before the `..` after it.
    let directory = checkout.join(named).canonicalize().ok()?;
    let repository = common_of(&directory)?;
    Some(GitUse {
        directory,
        repository,
    })
}

fn common_of(directory: &Path) -> Option<PathBuf> {
    let file = directory.join("commondir");
    if !present(&file).ok()? {
        // A worktree entry that lost the file is damaged, not a repository.
        return directory
            .join("objects")
            .is_dir()
            .then(|| directory.to_path_buf());
    }
    let named = fs::read_to_string(file)
        .ok()
        .filter(|text| !text.is_empty())?;
    let named = named.trim_end_matches(['\n', '\r']);
    directory.join(named).canonicalize().ok()
}

/// The `.git` file that an entry names.
pub(in crate::lean) fn registered_checkout(admin: &Path) -> Examined<PathBuf> {
    match fs::read_to_string(admin.join("gitdir")) {
        Ok(registered) => Ok(resolve(admin, registered.trim_end())),
        Err(error) if error.kind() == ErrorKind::NotFound => foreign("Git no longer registers it"),
        Err(_) => Err(Link::Unreachable),
    }
}

fn resolve(base: &Path, link: &str) -> PathBuf {
    let mut path = PathBuf::new();
    for component in base.join(link).components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                path.pop();
            }
            component => path.push(component),
        }
    }
    path
}
