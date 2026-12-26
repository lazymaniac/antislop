//! Durable user-owned locations, independent of disposable worktrees.
use crate::{Error, Result};
use std::path::{Path, PathBuf};

fn environment_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Shared user configuration. Resolving a location creates no files.
pub fn config_dir() -> Result<PathBuf> {
    if let Some(path) = environment_path("ANTISLOP_CONFIG_DIR") {
        return Ok(path);
    }
    if let Some(path) = environment_path("XDG_CONFIG_HOME") {
        return Ok(path.join("antislop"));
    }
    environment_path("HOME")
        .map(|path| path.join(".config/antislop"))
        .ok_or_else(|| {
            Error::Invalid(
                "no user configuration directory: set HOME or ANTISLOP_CONFIG_DIR".into(),
            )
        })
}

/// A small file of the user, or nothing if it is missing or damaged.
pub(in crate::lean) fn read_user_file<T: serde::de::DeserializeOwned>(file: &Path) -> Option<T> {
    serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()
}

/// Replaces a small file of the user as a whole.
pub(in crate::lean) fn write_user_file(file: &Path, content: &impl serde::Serialize) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = file.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    let temporary = file.with_extension("json.tmp");
    std::fs::write(&temporary, serde_json::to_string_pretty(content)?)?;
    std::fs::rename(&temporary, file)?;
    Ok(())
}

/// The global runtime root; project state is always derived from stable identity.
pub fn state_root() -> Result<PathBuf> {
    resolve_state_root(
        environment_path("ANTISLOP_STATE_ROOT"),
        environment_path("XDG_STATE_HOME"),
        environment_path("HOME"),
    )
}

fn resolve_state_root(
    explicit: Option<PathBuf>,
    xdg: Option<PathBuf>,
    home: Option<PathBuf>,
) -> Result<PathBuf> {
    let path = explicit
        .or_else(|| xdg.map(|path| path.join("antislop")))
        .or_else(|| home.map(|path| path.join(".local/state/antislop")))
        .ok_or_else(|| {
            Error::Invalid(
                "no durable runtime root: set ANTISLOP_STATE_ROOT, XDG_STATE_HOME or HOME".into(),
            )
        })?;
    crate::require(
        path.is_absolute(),
        "runtime root must be an absolute path, independent of the current worktree",
    )?;
    Ok(path)
}

/// Resolves and claims the project's state directory.
pub fn project_state(project: &Path) -> Result<PathBuf> {
    let root = state_root()?;
    let path = state_in_root(&root, project)?;
    let legacy = root.join("projects").join(project_identity(project)?);
    if path != legacy {
        // Claim the readable name so another project with the same name picks a suffix.
        claim_directory(&path)?;
        let marker = path.join(MARKER);
        if !marker.exists() {
            std::fs::write(marker, project_identity(project)?)?;
        }
    }
    Ok(path)
}

/// Creates the state directory private to the user. Earlier versions left it
/// open to reading by others, which every later start then refused.
fn claim_directory(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    // Never through a symlink: what it points at is not ours to change.
    if let Ok(metadata) = path.symlink_metadata()
        && metadata.is_dir()
        && metadata.permissions().mode() & 0o077 != 0
    {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    super::daemon::private_directory(path)
}

/// Records which project owns a readable state directory.
const MARKER: &str = ".project-id";

fn state_in_root(root: &Path, project: &Path) -> Result<PathBuf> {
    let (identity, name) = identity_and_name(project)?;
    let projects = root.join("projects");
    // Directories created before readable names are keyed by the identity hash.
    let legacy = projects.join(&identity);
    if legacy.exists() {
        return Ok(legacy);
    }
    let owned = |path: &Path| match std::fs::read_to_string(path.join(MARKER)) {
        Ok(text) => Some(text.trim() == identity),
        Err(_) => (!path.exists()).then_some(true),
    };
    let plain = projects.join(&name);
    if owned(&plain) == Some(true) {
        return Ok(plain);
    }
    Ok(projects.join(format!("{name}-{}", &identity[..identity.len().min(8)])))
}

fn readable_name(path: &Path) -> String {
    let name: String = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let name = name.trim_start_matches('.');
    if name.is_empty() {
        "project".into()
    } else {
        name.into()
    }
}

/// Stable repository identity; linked worktrees share their common Git directory.
pub fn project_identity(project: &Path) -> Result<String> {
    Ok(identity_and_name(project)?.0)
}

fn identity_and_name(project: &Path) -> Result<(String, String)> {
    let project = project.canonicalize()?;
    let output = super::git::git(&project, &["rev-parse", "--git-common-dir"])?;
    let (kind, identity) = if output.status.success() {
        let common = String::from_utf8(output.stdout)
            .map_err(|error| Error::Invalid(format!("git common directory: {error}")))?;
        (
            "git",
            project.join(common.trim_end_matches('\n')).canonicalize()?,
        )
    } else {
        // A broken or inaccessible repository must not silently select a new database.
        let has_git = project
            .ancestors()
            .any(|path| path.join(".git").symlink_metadata().is_ok());
        if has_git || !String::from_utf8_lossy(&output.stderr).contains("not a git repository") {
            return Err(Error::Invalid(format!(
                "git common directory: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        ("directory", project)
    };
    let mut key = kind.as_bytes().to_vec();
    key.push(0);
    key.extend_from_slice(identity.as_os_str().as_encoded_bytes());
    let named = if kind == "git" && identity.file_name().is_some_and(|n| n == ".git") {
        identity.parent().unwrap_or(&identity)
    } else {
        &identity
    };
    Ok((crate::hash(&key), readable_name(named)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_claimed_state_directory_is_private_even_if_it_was_left_open() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let root = tempfile::tempdir().unwrap();
        let mode = |path: &Path| path.metadata().unwrap().permissions().mode() & 0o777;
        let fresh = root.path().join("projects/fresh");
        claim_directory(&fresh).unwrap();
        assert_eq!(mode(&fresh), 0o700);

        let open = root.path().join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
        let link = root.path().join("link");
        symlink(&open, &link).unwrap();
        assert!(claim_directory(&link).is_err());
        assert_eq!(mode(&open), 0o755, "a symlink's target stays as it was");
        claim_directory(&open).unwrap();
        assert_eq!(mode(&open), 0o700);
    }

    #[test]
    fn state_root_precedence_is_explicit_then_xdg_then_home_without_writes() {
        let explicit = PathBuf::from("/fixture/explicit");
        let xdg = PathBuf::from("/fixture/xdg");
        let home = PathBuf::from("/fixture/home");
        assert_eq!(
            resolve_state_root(
                Some(explicit.clone()),
                Some(xdg.clone()),
                Some(home.clone())
            )
            .unwrap(),
            explicit
        );
        assert_eq!(
            resolve_state_root(None, Some(xdg), Some(home.clone())).unwrap(),
            PathBuf::from("/fixture/xdg/antislop")
        );
        assert_eq!(
            resolve_state_root(None, None, Some(home)).unwrap(),
            PathBuf::from("/fixture/home/.local/state/antislop")
        );
        assert!(resolve_state_root(None, None, None).is_err());
        assert!(resolve_state_root(Some("relative".into()), None, None).is_err());
    }

    #[test]
    fn linked_worktrees_share_state_and_cleanup_does_not_remove_it() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("project");
        std::fs::create_dir(&project).unwrap();
        super::super::git::ok(&project, &["init", "--quiet", "-b", "main"]).unwrap();
        super::super::git::ok(
            &project,
            &[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.test",
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "--quiet",
                "--allow-empty",
                "-m",
                "fixture",
            ],
        )
        .unwrap();
        let checkout = temp.path().join("checkout");
        super::super::git::ok(
            &project,
            &[
                "worktree",
                "add",
                "--quiet",
                "--detach",
                checkout.to_str().unwrap(),
            ],
        )
        .unwrap();
        let root = temp.path().join("durable");
        let primary_state = state_in_root(&root, &project).unwrap();
        assert_eq!(primary_state, state_in_root(&root, &checkout).unwrap());
        assert!(!root.exists(), "resolving identity must create nothing");
        std::fs::create_dir_all(&primary_state).unwrap();
        std::fs::write(
            primary_state.join(MARKER),
            project_identity(&project).unwrap(),
        )
        .unwrap();
        let evidence = primary_state.join("checkpoint");
        std::fs::write(&evidence, "retained").unwrap();
        super::super::git::ok(
            &project,
            &["worktree", "remove", checkout.to_str().unwrap()],
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(evidence).unwrap(), "retained");
        assert_eq!(primary_state, state_in_root(&root, &project).unwrap());
    }

    #[test]
    fn canonical_non_git_directories_have_distinct_stable_state() {
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("one");
        let second = temp.path().join("two");
        std::fs::create_dir(&first).unwrap();
        std::fs::create_dir(&second).unwrap();
        let alias = temp.path().join("alias");
        std::os::unix::fs::symlink(&first, &alias).unwrap();
        let root = temp.path().join("durable");
        assert_eq!(
            state_in_root(&root, &first).unwrap(),
            state_in_root(&root, &alias).unwrap()
        );
        assert_ne!(
            state_in_root(&root, &first).unwrap(),
            state_in_root(&root, &second).unwrap()
        );
        assert!(!root.exists());
    }
}
