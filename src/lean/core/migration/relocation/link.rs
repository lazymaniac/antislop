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
    match text.trim_end().strip_prefix("gitdir: ") {
        Some(directory) => Ok(directory.to_owned()),
        None => foreign("its .git file is broken"),
    }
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
