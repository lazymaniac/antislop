//! Durable user-owned locations, independent of disposable worktrees.
use super::daemon::state_lock_owner;
use super::git;
use super::names::is_sha256_hex;
use super::process_tree::{kill_leftovers, terminate_validation_leftovers};
use crate::config::SETTINGS_FILE;
use crate::{Error, Result, hash, require};
use std::ffi::OsString;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStringExt;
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
    write_user_text(file, &serde_json::to_string_pretty(content)?)
}

/// As `write_user_file`, for a file that is no JSON. A reader finds the old
/// text or the new one, also after a crash.
pub(crate) fn write_user_text(file: &Path, text: &str) -> Result<()> {
    private_parent(file)?;
    let temporary = file.with_extension("tmp");
    let mut written = File::create(&temporary)?;
    written.write_all(text.as_bytes())?;
    written.sync_all()?;
    std::fs::rename(&temporary, file)?;
    Ok(())
}

fn private_parent(file: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = file.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    Ok(())
}

/// The file with the settings for every project.
pub fn shared_settings() -> Result<PathBuf> {
    Ok(config_dir()?.join(SETTINGS_FILE))
}

/// Makes sure that the file with the shared settings is there, so that every
/// process knows it by one path. An empty one changes nothing.
pub(crate) fn create_settings(file: &Path) -> Result<PathBuf> {
    if !file.exists() {
        private_parent(file)?;
        File::options().create(true).append(true).open(file)?;
    }
    Ok(file.canonicalize()?)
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

pub(in crate::lean) const RENAMED_FROM: &str = ".renamed-from";

const NAMES_LOCK: &str = ".names.lock";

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
    let _names = lock_names(&projects)?;
    let Some(path) = existing_state(&projects, &identity, &name) else {
        return Ok(ProjectState {
            path: new_state(&projects, &identity, &name)?,
            notice: None,
        });
    };
    require_real_directory(&path)?;
    claim_directory(&path)?;
    let (path, notice) = settle_name(&projects, path, &identity, &name);
    // A directory keyed by the hash may not have a marker yet.
    let marker = path.join(MARKER);
    if !marker.exists() {
        fs::write(marker, &identity)?;
    }
    Ok(ProjectState { path, notice })
}

fn new_state(projects: &Path, identity: &str, name: &str) -> Result<PathBuf> {
    loop {
        let path = free_name(projects, identity, name).ok_or_else(|| {
            Error::Invalid(format!(
                "every state directory name for project {name} is taken in {}",
                projects.display()
            ))
        })?;
        if create_state(projects, &path, identity)? {
            return Ok(path);
        }
        if let Some(path) = existing_state(projects, identity, name) {
            claim_directory(&path)?;
            return Ok(path);
        }
    }
}

fn free_name(projects: &Path, identity: &str, name: &str) -> Option<PathBuf> {
    bounded_names(name, identity)
        .into_iter()
        .map(|name| projects.join(name))
        .find(|path| !occupied(path))
}

fn lock_names(projects: &Path) -> Result<File> {
    use std::os::unix::fs::DirBuilderExt;
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(projects)?;
    let lock = open_lock(&projects.join(NAMES_LOCK))?;
    loop {
        // SAFETY: flock on a descriptor owned by this frame.
        if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) } == 0 {
            return Ok(lock);
        }
        let error = io::Error::last_os_error();
        if error.kind() != ErrorKind::Interrupted {
            return Err(error.into());
        }
    }
}

pub(in crate::lean) fn open_lock(path: &Path) -> Result<File> {
    Ok(OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?)
}

pub(in crate::lean) fn try_lock(lock: &File) -> bool {
    // SAFETY: flock on a descriptor the caller owns.
    unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) == 0 }
}

pub(in crate::lean) fn moved(state: &Path) -> Error {
    Error::Invalid(format!(
        "state moved; reopen antislop (the project state is no longer at {})",
        state.display()
    ))
}

fn require_real_directory(path: &Path) -> Result<()> {
    require(
        !path.symlink_metadata()?.file_type().is_symlink(),
        &format!(
            "{} is a symlink, which antislop neither follows nor renames; move the directory \
             it points to there, or pass --state to use it where it is",
            path.display()
        ),
    )
}

fn settle_name(
    projects: &Path,
    selected: PathBuf,
    identity: &str,
    name: &str,
) -> (PathBuf, Option<String>) {
    let breaks = breaks_bounds(&selected, identity, name);
    let held = if breaks {
        match hold(&selected) {
            Ok(lock) => Some(lock),
            Err(notice) => return (selected, Some(notice)),
        }
    } else {
        None
    };
    if let Some(notice) = second_database(projects, &selected, identity, name) {
        return (selected, Some(notice));
    }
    if held.is_none() {
        return (selected, None);
    }
    match rename_state(projects, &selected, identity, name) {
        Ok(renamed) => renamed,
        Err(error) => {
            let notice = format!(
                "could not give the project state directory {} a compact name: {error}; it \
                 keeps its name and the next start retries",
                selected.display()
            );
            (selected, Some(notice))
        }
    }
}

fn breaks_bounds(directory: &Path, identity: &str, name: &str) -> bool {
    let Some(directory) = directory.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    directory == identity
        || (!is_plain(name)
            && (directory == name || directory == suffixed(name, identity, SUFFIXES[0])))
}

fn hold(directory: &Path) -> std::result::Result<File, String> {
    let shown = directory.display();
    let lock = open_lock(&directory.join("core.lock")).map_err(|error| {
        format!("could not lock {shown}: {error}; it keeps its name and the next start retries")
    })?;
    if try_lock(&lock) {
        return Ok(lock);
    }
    let daemon = match state_lock_owner(directory) {
        Some(pid) => format!("the antislop daemon (pid {pid})"),
        None => "another antislop process".into(),
    };
    Err(format!(
        "the compact name of the project state directory {shown} is pending while {daemon} \
         runs on it; reopening antislop after it stops completes the rename"
    ))
}

fn second_database(projects: &Path, selected: &Path, identity: &str, name: &str) -> Option<String> {
    let mut others = marked_directories(projects, identity, name);
    others.push(projects.join(identity));
    others.retain(|path| path != selected && path.join("core.db").exists());
    others.sort();
    others.dedup();
    let others: Vec<_> = others
        .iter()
        .map(|path| path.display().to_string())
        .collect();
    (!others.is_empty()).then(|| {
        format!(
            "{} and {} both hold a database for this project; antislop uses {} and neither \
             renames, merges nor removes either. Move the one you do not need out of {}, then \
             reopen antislop",
            selected.display(),
            others.join(" and "),
            selected.display(),
            projects.display()
        )
    })
}

/// The former path of the state directory while a start still has to carry its
/// contents over. None when the file names `state`, a real path, itself: that
/// is left when the directory could not be renamed, and nothing has moved.
pub(in crate::lean) fn unfinished_rename(state: &Path) -> Result<Option<PathBuf>> {
    let file = state.join(RENAMED_FROM);
    let former = match fs::read(&file) {
        Ok(bytes) => PathBuf::from(OsString::from_vec(bytes)),
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(Error::Invalid(format!(
                "could not read {}: {error}",
                file.display()
            )));
        }
    };
    Ok((former.is_absolute() && former != state).then_some(former))
}

fn rename_state(
    projects: &Path,
    selected: &Path,
    identity: &str,
    name: &str,
) -> Result<(PathBuf, Option<String>)> {
    let former = selected.canonicalize()?;
    require(
        unfinished_rename(&former)?.is_none(),
        "the daemon has not finished an earlier rename yet",
    )?;
    kill_leftovers(&former);
    terminate_validation_leftovers(&former);
    write_synced(&former, MARKER, identity.as_bytes())?;
    write_synced(&former, RENAMED_FROM, former.as_os_str().as_encoded_bytes())?;
    sync_directory(&former)?;
    let target = free_name(projects, identity, name).ok_or_else(|| {
        Error::Invalid(format!(
            "every compact name for project {name} is taken in {}",
            projects.display()
        ))
    })?;
    fs::rename(&former, &target)?;
    let unsynced = sync_directory(projects).err().map(|error| {
        format!(
            "renamed the project state directory to {}, but could not sync {}: {error}",
            target.display(),
            projects.display()
        )
    });
    Ok((target, unsynced))
}

pub(in crate::lean) fn write_synced(directory: &Path, name: &str, contents: &[u8]) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    file.write_all(contents)?;
    file.as_file().sync_all()?;
    file.persist(directory.join(name))
        .map_err(|error| error.error)?;
    Ok(())
}

pub(in crate::lean) fn sync_directory(directory: &Path) -> Result<()> {
    Ok(File::open(directory)?.sync_all()?)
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
    let owned = marked_directories(projects, identity, name);
    owned
        .iter()
        .find(|path| has_database(path))
        .or(owned.first())
        .cloned()
        .or_else(|| legacy.exists().then_some(legacy))
}

fn marked_directories(projects: &Path, identity: &str, name: &str) -> Vec<PathBuf> {
    let mut names = bounded_names(name, identity);
    // Earlier versions used the project name whatever its length or form.
    names.extend([name.to_owned(), suffixed(name, identity, SUFFIXES[0])]);
    names
        .into_iter()
        .map(|name| projects.join(name))
        .filter(|path| {
            fs::read_to_string(path.join(MARKER)).is_ok_and(|text| text.trim() == identity)
        })
        .collect()
}

fn is_plain(name: &str) -> bool {
    name.len() <= PLAIN_NAME && !is_sha256_hex(name) && uuid::Uuid::try_parse(name).is_err()
}

/// Names for a new directory, in order of preference.
fn bounded_names(name: &str, identity: &str) -> Vec<String> {
    let cut = super::names::readable_label(name).unwrap_or_else(|| {
        // The start of a UUID or digest still helps to recognize the project.
        match name[..name.len().min(8)].trim_end_matches('-') {
            "" => "project",
            start => start,
        }
    });
    is_plain(name)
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
        fs::write(staged.join(MARKER), identity)?;
        Ok(fs::rename(&staged, path)?)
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

/// `project_identity` of the repository whose common directory has the real path `common`.
pub(in crate::lean) fn repository_identity(common: &Path) -> String {
    identity_hash("git", common)
}

fn identity_hash(kind: &str, path: &Path) -> String {
    let mut key = kind.as_bytes().to_vec();
    key.push(0);
    key.extend_from_slice(path.as_os_str().as_encoded_bytes());
    hash(&key)
}

fn identity_and_name(project: &Path) -> Result<(String, String)> {
    let (kind, identity) = identified_directory(&project.canonicalize()?)?;
    let named = if kind == "git" && identity.file_name().is_some_and(|n| n == ".git") {
        identity.parent().unwrap_or(&identity)
    } else {
        &identity
    };
    Ok((identity_hash(kind, &identity), readable_name(named)))
}

/// The directory that identifies `project`, with its kind: the Git common
/// directory, or `project` itself outside Git.
fn identified_directory(project: &Path) -> Result<(&'static str, PathBuf)> {
    let output = git::git(project, &["rev-parse", "--git-common-dir"])?;
    if output.status.success() {
        let common = String::from_utf8(output.stdout)
            .map_err(|error| Error::Invalid(format!("git common directory: {error}")))?;
        let common = project.join(common.trim_end_matches('\n'));
        Ok(("git", common.canonicalize()?))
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
        Ok(("directory", project.to_path_buf()))
    }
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
            .filter(|name| name != NAMES_LOCK)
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
    fn directories_whose_names_break_the_bounds_are_renamed_to_compact_ones() {
        let long = "long-project-name-".repeat(6);
        let digest = crate::hash("name");
        let cases = ["app", &long, UUID, &digest];
        for (name, form) in cases
            .iter()
            .flat_map(|name| [0, 1, 2].map(|form| (*name, form)))
        {
            if name == "app" && form != 2 {
                continue;
            }
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().join("durable");
            let mine = project(temp.path(), "a", name);
            let identity = project_identity(&mine).unwrap();
            let directory = match form {
                0 => name.to_owned(),
                1 => suffixed(name, &identity, 8),
                _ => identity.clone(),
            };
            let owner = (form != 2).then_some(mine.as_path());
            let former = state(&root, &directory, owner, true)
                .canonicalize()
                .unwrap();
            std::fs::write(former.join("core.db"), "data").unwrap();
            assert_eq!(
                find_in_root(&root, &mine)
                    .unwrap()
                    .unwrap()
                    .canonicalize()
                    .unwrap(),
                former,
                "finding the state renames nothing"
            );
            let mut leftovers = [
                (
                    super::super::process_tree::MARKER,
                    format!("{}#1-0", former.display()),
                ),
                (
                    super::super::process_tree::VALIDATOR_MARKER,
                    super::super::process_tree::validator_marker(&former, "op"),
                ),
            ]
            .map(|(variable, marker)| {
                std::process::Command::new("python3")
                    .args(["-c", "import time;time.sleep(60)"])
                    .env(variable, marker)
                    .spawn()
                    .unwrap()
            });

            let opened = open_in_root(&root, &mine).unwrap();

            assert_eq!(opened.notice, None);
            assert_eq!(name_of(&opened.path), bounded_names(name, &identity)[0]);
            assert!(super::super::names::is_compact(name_of(&opened.path)));
            assert_eq!(entries(&root), [name_of(&opened.path)]);
            let read = |file| std::fs::read_to_string(opened.path.join(file)).unwrap();
            assert_eq!(read("core.db"), "data");
            assert_eq!(read(MARKER), identity);
            assert_eq!(read(RENAMED_FROM), former.to_str().unwrap());
            for leftover in &mut leftovers {
                assert!(!leftover.wait().unwrap().success(), "leftover was stopped");
            }
            assert_eq!(open(&root, &mine), opened.path);
            assert_eq!(read(RENAMED_FROM), former.to_str().unwrap());
        }
    }

    #[test]
    fn two_owned_databases_are_kept_apart_and_reported() {
        let long = "long-project-name-".repeat(6);
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("durable");
        let mine = project(temp.path(), "a", &long);
        let identity = project_identity(&mine).unwrap();
        let legacy = state(&root, &identity, None, true);
        let other = state(&root, &long, Some(&mine), true);
        std::fs::write(legacy.join("core.db"), "legacy").unwrap();
        std::fs::write(other.join("core.db"), "other").unwrap();

        let opened = open_in_root(&root, &mine).unwrap();

        assert_eq!(opened.path, legacy, "the resolver's choice is kept");
        let notice = opened.notice.unwrap();
        for path in [&legacy, &other] {
            assert!(notice.contains(path.to_str().unwrap()), "{notice}");
        }
        assert!(notice.contains("Move the one you do not need"), "{notice}");
        let read = |path: &Path| std::fs::read_to_string(path.join("core.db")).unwrap();
        assert_eq!(
            (read(&legacy), read(&other)),
            ("legacy".into(), "other".into())
        );
        let mut expected = [identity, long];
        expected.sort();
        assert_eq!(entries(&root), expected);
        assert!(!legacy.join(RENAMED_FROM).exists());
    }

    #[test]
    fn an_occupied_target_is_never_overwritten() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("durable");
        let mine = project(temp.path(), "a", "app");
        let identity = project_identity(&mine).unwrap();
        let other = project(temp.path(), "b", "app");
        let names = bounded_names("app", &identity);
        let taken = state(&root, &names[0], Some(&other), false);
        std::os::unix::fs::symlink("missing", root.join("projects").join(&names[1])).unwrap();
        std::fs::write(root.join("projects").join(&names[2]), "a file").unwrap();
        let legacy = state(&root, &identity, None, true);
        for name in &names[3..] {
            std::fs::create_dir(root.join("projects").join(name)).unwrap();
        }

        let full = open_in_root(&root, &mine).unwrap();
        assert_eq!(full.path, legacy);
        let notice = full.notice.unwrap();
        assert!(
            notice.contains("is taken") && notice.contains("retries"),
            "{notice}"
        );

        std::fs::remove_dir(root.join("projects").join(&names[3])).unwrap();
        let opened = open_in_root(&root, &mine).unwrap();
        assert_eq!(
            (name_of(&opened.path), opened.notice),
            (names[3].as_str(), None)
        );
        assert!(!legacy.exists());
        assert_eq!(
            std::fs::read_to_string(taken.join(MARKER)).unwrap(),
            project_identity(&other).unwrap()
        );
        assert!(!taken.join("core.db").exists());
        assert_eq!(
            std::fs::read_to_string(root.join("projects").join(&names[2])).unwrap(),
            "a file"
        );
    }

    #[test]
    fn a_failed_rename_keeps_the_directory_usable_and_is_retried() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("durable");
        let mine = project(temp.path(), "a", "app");
        let identity = project_identity(&mine).unwrap();
        let legacy = state(&root, &identity, None, true);
        let projects = root.join("projects");
        std::fs::write(projects.join(NAMES_LOCK), "").unwrap();
        let mode =
            |mode| std::fs::set_permissions(&projects, std::fs::Permissions::from_mode(mode));
        mode(0o500).unwrap();

        let failed = open_in_root(&root, &mine);
        mode(0o700).unwrap();
        let failed = failed.unwrap();

        assert_eq!(failed.path, legacy);
        let notice = failed.notice.unwrap();
        assert!(
            notice.contains("could not give") && notice.contains("retries"),
            "{notice}"
        );
        let real = legacy.canonicalize().unwrap();
        let named = std::fs::read(real.join(RENAMED_FROM)).unwrap();
        assert_eq!(named, real.as_os_str().as_encoded_bytes());
        assert_eq!(unfinished_rename(&real).unwrap(), None, "nothing moved");
        assert_eq!(name_of(&open(&root, &mine)), "app");
        assert_eq!(entries(&root), ["app"]);
    }

    #[test]
    fn a_symlinked_state_directory_is_neither_followed_nor_renamed() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("durable");
        let mine = project(temp.path(), "a", "app");
        let identity = project_identity(&mine).unwrap();
        let elsewhere = temp.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("core.db"), "data").unwrap();
        std::fs::create_dir_all(root.join("projects")).unwrap();
        let link = root.join("projects").join(&identity);
        std::os::unix::fs::symlink(&elsewhere, &link).unwrap();

        let error = open_in_root(&root, &mine).unwrap_err().to_string();

        assert!(error.contains("is a symlink"), "{error}");
        assert!(error.contains(link.to_str().unwrap()), "{error}");
        assert!(error.contains("--state"), "{error}");
        assert_eq!(entries(&root), [identity]);
        assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
        let kept: Vec<_> = std::fs::read_dir(&elsewhere).unwrap().collect();
        assert_eq!(kept.len(), 1, "nothing is written through the link");
    }

    #[test]
    fn an_explicit_state_directory_is_never_renamed() {
        let temp = tempfile::tempdir().unwrap();
        let mine = project(temp.path(), "a", "app");
        let explicit = state(temp.path(), &project_identity(&mine).unwrap(), None, true);
        claim_directory(&explicit).unwrap();
        let options = crate::lean::cli::Options {
            project: mine,
            config: temp.path().join("settings.toml"),
            state: Some(explicit.clone()),
            conversation: None,
            new: false,
            message: None,
        };

        let prepared = options.prepare().unwrap();

        assert_eq!(prepared.path, explicit.canonicalize().unwrap());
        assert_eq!(prepared.notice, None);
        assert!(!explicit.join(RENAMED_FROM).exists());
        assert_eq!(entries(temp.path()), [name_of(&explicit)]);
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
