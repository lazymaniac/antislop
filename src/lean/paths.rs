//! Durable user-owned locations, independent of disposable worktrees.
use crate::{Error, Result};
use std::io::ErrorKind;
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

/// A project's claimed state directory.
#[derive(Debug)]
pub struct ProjectState {
    pub path: PathBuf,
    /// Something about the directory that the user should be told.
    pub notice: Option<String>,
}

/// The project's existing state directory, if it has one. Creates nothing.
pub fn find_project_state(project: &Path) -> Result<Option<PathBuf>> {
    find_in_root(&state_root()?, project)
}

/// The project's state directory, created if needed, private to the user and
/// marked as this project's.
pub fn open_project_state(project: &Path) -> Result<ProjectState> {
    open_in_root(&state_root()?, project)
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

/// Hex digits of the identity in a suffixed directory name, widened only when
/// the shorter name is taken.
const SUFFIXES: [usize; 4] = [8, 12, 16, 24];

/// Longest project name used unchanged as a directory name.
const PLAIN_NAME: usize = 40;

fn find_in_root(root: &Path, project: &Path) -> Result<Option<PathBuf>> {
    let (identity, name) = identity_and_name(project)?;
    Ok(existing_state(&root.join("projects"), &identity, &name))
}

fn open_in_root(root: &Path, project: &Path) -> Result<ProjectState> {
    let (identity, name) = identity_and_name(project)?;
    let projects = root.join("projects");
    let path = loop {
        if let Some(path) = existing_state(&projects, &identity, &name) {
            claim_directory(&path)?;
            // A directory keyed by the hash may not have a marker yet.
            let marker = path.join(MARKER);
            if !marker.exists() {
                std::fs::write(marker, &identity)?;
            }
            break path;
        }
        let path = bounded_names(&name, &identity)
            .into_iter()
            .map(|name| projects.join(name))
            .find(|path| !occupied(path))
            .ok_or_else(|| {
                Error::Invalid(format!(
                    "every state directory name for project {name} is taken in {}",
                    projects.display()
                ))
            })?;
        if create_state(&projects, &path, &identity)? {
            break path;
        }
        // Another process took the name first, perhaps for this project.
    };
    Ok(ProjectState { path, notice: None })
}

/// The directory that already belongs to the project. A database always wins
/// over an empty directory, so that a project never loses sight of its history.
fn existing_state(projects: &Path, identity: &str, name: &str) -> Option<PathBuf> {
    let has_database = |path: &PathBuf| path.join("core.db").exists();
    // Directories created before readable names are keyed by the identity hash.
    let legacy = projects.join(identity);
    if has_database(&legacy) {
        return Some(legacy);
    }
    let mut names = bounded_names(name, identity);
    // Earlier versions used the project name whatever its length or form.
    names.extend([name.to_owned(), suffixed(name, identity, SUFFIXES[0])]);
    let owned: Vec<_> = names
        .into_iter()
        .map(|name| projects.join(name))
        .filter(|path| {
            std::fs::read_to_string(path.join(MARKER)).is_ok_and(|text| text.trim() == identity)
        })
        .collect();
    owned
        .iter()
        .find(|path| has_database(path))
        .or(owned.first())
        .cloned()
        .or_else(|| legacy.exists().then_some(legacy))
}

/// Names for a new directory, in order of preference.
fn bounded_names(name: &str, identity: &str) -> Vec<String> {
    let digest = name.len() == 64 && name.bytes().all(|byte| byte.is_ascii_hexdigit());
    let plain = name.len() <= PLAIN_NAME && !digest && uuid::Uuid::try_parse(name).is_err();
    let cut = super::names::readable_label(name).unwrap_or_else(|| {
        // The start of a UUID or digest still helps to recognize the project.
        match name[..name.len().min(8)].trim_end_matches('-') {
            "" => "project",
            start => start,
        }
    });
    plain
        .then(|| name.to_owned())
        .into_iter()
        .chain(SUFFIXES.map(|width| suffixed(cut, identity, width)))
        .collect()
}

fn suffixed(name: &str, identity: &str, width: usize) -> String {
    format!("{name}-{}", &identity[..width])
}

/// Whether anything, even a dangling symlink, has this name. Any failure other
/// than a missing entry is reported.
pub(in crate::lean) fn present(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

/// `path` carried along when `former` moves to `current`; none when it is not
/// `former` or inside it. Whole components only: `/a/p` does not hold `/a/p-2`.
pub(in crate::lean) fn relocate(path: &Path, former: &Path, current: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(former).ok()?;
    Some(if rest.as_os_str().is_empty() {
        current.to_path_buf()
    } else {
        current.join(rest)
    })
}

/// Whether anything, even a dangling symlink, has this name.
fn occupied(path: &Path) -> bool {
    !matches!(present(path), Ok(false))
}

/// Creates a marked state directory in one step, so that no other process sees
/// it without its marker. False if the name was taken meanwhile.
fn create_state(projects: &Path, path: &Path, identity: &str) -> Result<bool> {
    let staged = projects.join(format!(".new-{}", crate::id()));
    let publish = || -> Result<()> {
        claim_directory(&staged)?;
        std::fs::write(staged.join(MARKER), identity)?;
        Ok(std::fs::rename(&staged, path)?)
    };
    match publish() {
        Ok(()) => Ok(true),
        Err(error) => {
            let _ = std::fs::remove_dir_all(&staged);
            if occupied(path) {
                Ok(false)
            } else {
                Err(error)
            }
        }
    }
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
        assert_eq!(find_in_root(&root, &project).unwrap(), None);
        assert!(!root.exists(), "finding the state must create nothing");
        let primary_state = open(&root, &project);
        assert_eq!(primary_state, open(&root, &checkout));
        assert_eq!(
            find_in_root(&root, &checkout).unwrap().as_ref(),
            Some(&primary_state)
        );
        let evidence = primary_state.join("checkpoint");
        std::fs::write(&evidence, "retained").unwrap();
        super::super::git::ok(
            &project,
            &["worktree", "remove", checkout.to_str().unwrap()],
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(evidence).unwrap(), "retained");
        assert_eq!(primary_state, open(&root, &project));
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
        assert_eq!(open(&root, &first), open(&root, &alias));
        assert_ne!(open(&root, &first), open(&root, &second));
    }

    const UUID: &str = "a8b470d0-ae3e-4833-a510-4b809fffd09a";

    fn open(root: &Path, project: &Path) -> PathBuf {
        open_in_root(root, project).unwrap().path
    }

    /// A project directory without Git, whose basename is `name`.
    fn project(temp: &Path, parent: &str, name: &str) -> PathBuf {
        let path = temp.join(parent).join(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    /// A state directory as an earlier version or another project left it.
    fn state(root: &Path, name: &str, owner: Option<&Path>, database: bool) -> PathBuf {
        let path = root.join("projects").join(name);
        std::fs::create_dir_all(&path).unwrap();
        if let Some(owner) = owner {
            std::fs::write(path.join(MARKER), project_identity(owner).unwrap()).unwrap();
        }
        if database {
            std::fs::write(path.join("core.db"), "").unwrap();
        }
        path
    }

    fn entries(root: &Path) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(root.join("projects"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn name_of(path: &Path) -> &str {
        path.file_name().unwrap().to_str().unwrap()
    }

    #[test]
    fn a_suffixed_project_keeps_its_directory_when_the_plain_one_disappears() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("durable");
        let first = project(temp.path(), "a", "app");
        let second = project(temp.path(), "b", "app");
        let identity = project_identity(&second).unwrap();
        let plain = open(&root, &first);
        let suffixed = open(&root, &second);
        assert_eq!(name_of(&plain), "app");
        assert_eq!(name_of(&suffixed), format!("app-{}", &identity[..8]));
        for path in [&plain, &suffixed] {
            let mode = path.metadata().unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
        assert_eq!(
            std::fs::read_to_string(suffixed.join(MARKER)).unwrap(),
            identity
        );
        std::fs::remove_dir_all(&plain).unwrap();
        assert_eq!(
            find_in_root(&root, &second).unwrap().as_ref(),
            Some(&suffixed)
        );
        assert_eq!(open(&root, &second), suffixed);
        assert_eq!(entries(&root), [name_of(&suffixed)]);
    }

    #[test]
    fn new_directories_have_bounded_names_without_full_identities() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("durable");
        let long = "long-project-name-".repeat(6);
        let digest = crate::hash("name");
        for (name, start) in [
            (long.as_str(), "long-project-name-long-p"),
            (UUID, "a8b470d0"),
            (&UUID.replace('-', ""), "a8b470d0"),
            (&digest, &digest[..8]),
        ] {
            let project = project(temp.path(), "new", name);
            let identity = project_identity(&project).unwrap();
            let path = open(&root, &project);
            assert_eq!(name_of(&path), format!("{start}-{}", &identity[..8]));
            for candidate in bounded_names(name, &identity) {
                assert!(super::super::names::is_compact(&candidate), "{candidate}");
            }
        }
        let limit = "x".repeat(PLAIN_NAME);
        let fits = project(temp.path(), "new", &limit);
        assert_eq!(name_of(&open(&root, &fits)), limit);
    }

    #[test]
    fn directories_of_other_projects_or_without_a_marker_are_never_adopted() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("durable");
        let other = project(temp.path(), "a", "app");
        let mine = project(temp.path(), "b", "app");
        let identity = project_identity(&mine).unwrap();
        let name = |width| suffixed("app", &identity, width);
        state(&root, "app", None, true);
        state(&root, &name(8), Some(&other), true);
        std::os::unix::fs::symlink("missing", root.join("projects").join(name(12))).unwrap();
        assert_eq!(find_in_root(&root, &mine).unwrap(), None);
        let opened = open(&root, &mine);
        assert_eq!(name_of(&opened), name(16));
        assert_eq!(open(&root, &mine), opened);

        std::fs::remove_dir_all(&opened).unwrap();
        state(&root, &name(16), Some(&other), false);
        state(&root, &name(24), Some(&other), false);
        assert!(open_in_root(&root, &mine).is_err());
        assert_eq!(entries(&root).len(), 5, "no staged directory is left");
    }

    #[test]
    fn directories_with_earlier_unbounded_names_stay_in_use() {
        let long = "long-project-name-".repeat(6);
        let digest = crate::hash("name");
        for name in [long.as_str(), UUID, &digest] {
            for with_suffix in [false, true] {
                let temp = tempfile::tempdir().unwrap();
                let root = temp.path().join("durable");
                let mine = project(temp.path(), "a", name);
                let directory = if with_suffix {
                    suffixed(name, &project_identity(&mine).unwrap(), 8)
                } else {
                    name.to_owned()
                };
                let existing = state(&root, &directory, Some(&mine), true);
                assert_eq!(
                    find_in_root(&root, &mine).unwrap().as_ref(),
                    Some(&existing)
                );
                assert_eq!(open(&root, &mine), existing);
                assert_eq!(entries(&root), [directory]);
            }
        }
    }

    #[test]
    fn a_directory_with_a_database_wins_and_the_hash_directory_comes_first() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("durable");
        let name = "long-project-name-".repeat(6);
        let mine = project(temp.path(), "a", &name);
        let identity = project_identity(&mine).unwrap();
        let find = || find_in_root(&root, &mine).unwrap().unwrap();

        let legacy = state(&root, &identity, None, false);
        assert_eq!(find(), legacy);
        let bounded = state(
            &root,
            &bounded_names(&name, &identity)[1],
            Some(&mine),
            false,
        );
        assert_eq!(find(), bounded, "a marked directory before an empty legacy");
        let unbounded = state(&root, &name, Some(&mine), true);
        assert_eq!(find(), unbounded, "a database before an empty directory");
        std::fs::write(bounded.join("core.db"), "").unwrap();
        assert_eq!(find(), bounded);
        std::fs::write(legacy.join("core.db"), "").unwrap();
        assert_eq!(find(), legacy);
        assert_eq!(open(&root, &mine), legacy);
        assert_eq!(
            std::fs::read_to_string(legacy.join(MARKER)).unwrap(),
            identity
        );
        assert_eq!(entries(&root).len(), 3);
    }

    #[test]
    fn concurrent_first_opens_agree_on_one_directory() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("durable");
        let mine = project(temp.path(), "a", "app");
        let opened: Vec<_> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..8).map(|_| scope.spawn(|| open(&root, &mine))).collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert!(opened.iter().all(|path| name_of(path) == "app"));
        assert_eq!(entries(&root), ["app"]);
    }
}
