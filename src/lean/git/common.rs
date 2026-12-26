use super::*;

/// The Git directory that a repository and its worktrees share.
pub(crate) fn common_directory(path: &Path) -> Result<PathBuf> {
    Ok(PathBuf::from(ok(
        path,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?))
}

/// The repository a linked worktree belongs to, read from the worktree itself.
pub fn worktree_project(path: &Path) -> Result<PathBuf> {
    let common = common_directory(path)?;
    match (common.file_name(), common.parent()) {
        (Some(name), Some(project)) if name == ".git" => Ok(project.to_path_buf()),
        _ => Err(Error::Invalid(format!(
            "worktree {} belongs to no project checkout",
            path.display()
        ))),
    }
}
