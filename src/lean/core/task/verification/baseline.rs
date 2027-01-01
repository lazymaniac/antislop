//! The checkout where project checks run on any commit: the result of a task, its
//! base, or the joined work of a plan. A `git worktree
//! prune` can take its entry away and another worktree can then get the same
//! one, so what is at its place is decided before any Git command runs there.

use crate::lean::code_review::Private;
use crate::lean::core::migration::relocation::BASELINE;
use crate::lean::core::migration::relocation::link::{
    Entry, Link, entry_of, leads_elsewhere, registered_checkout, require_directory,
};
use crate::lean::paths::present;
use crate::lean::*;
use std::fs::{self, File};
use std::ops::Deref;

/// Build tools add output for every base. Beyond this size the baseline starts
/// over, which costs one full build here and in every review that runs.
const MAX_BYTES: u64 = 30_000_000_000;

/// The baseline, for as long as a check needs it. Agents copy its build output,
/// and wait for that until this is dropped.
#[derive(Debug)]
pub(in crate::lean::core) struct Baseline {
    path: PathBuf,
    _alone: File,
}

impl Deref for Baseline {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}

/// What is at the baseline's place, when it is not refused.
enum Found {
    /// Nothing, or an empty directory.
    Nothing,
    /// A baseline Git can work in.
    Usable,
    /// antislop's own baseline, whose entry Git pruned or gave to another checkout,
    /// or that a review of a project without Git made for its private repository.
    Stale,
}

/// Why a directory at the baseline's place is left alone.
type Examined<T> = std::result::Result<T, String>;

impl Core {
    pub(in crate::lean::core) fn baseline_path(&self) -> PathBuf {
        self.state.join(BASELINE)
    }

    /// One checkout serves every baseline, so its build output is reused until it
    /// is too large. No hook runs in it: a review checks commits whose hooks
    /// nobody has read yet.
    pub(in crate::lean::core) fn baseline_checkout(
        &self,
        project: &Path,
        base: &str,
    ) -> Result<Baseline> {
        let path = self.state.canonicalize()?.join(BASELINE);
        let found = found_at(project, &path, &self.store.former_paths(&path)?)?;
        if matches!(found, Found::Nothing) {
            create_directory(directory_of(&path))?;
        }
        let alone = alone(&path)?;
        match found {
            Found::Usable => {
                git::reset_to_commit(&path, base)?;
                git::limit_build_output(&path, MAX_BYTES)?;
                return Ok(Baseline {
                    path,
                    _alone: alone,
                });
            }
            Found::Stale => empty_stale(&path)?,
            Found::Nothing => {}
        }
        // A check never prunes, which could drop a checkout waiting for repair.
        // This takes over the path's own registration, even one locked by a
        // creation that was killed.
        git::add_detached(project, &path, base)?;
        Ok(Baseline {
            path,
            _alone: alone,
        })
    }
}

/// Waits until no agent copies the build output, which takes seconds. An agent
/// that waits for that holds the baseline itself and comes first: checks follow
/// each other without a pause, and it would never find one.
fn alone(baseline: &Path) -> Result<File> {
    let directory = directory_of(baseline);
    let _after_agents = File::open(baseline).and_then(|file| file.lock().map(|()| file));
    let locked = File::open(directory).and_then(|file| file.lock().map(|()| file));
    locked.map_err(|error| failed("lock", directory, error))
}

fn directory_of(baseline: &Path) -> &Path {
    baseline.parent().expect("the baseline has a directory")
}

fn create_directory(path: &Path) -> Result<()> {
    fs::create_dir_all(path).map_err(|error| failed("create", path, error))
}

/// Reads the baseline's place without starting Git in it.
fn found_at(project: &Path, path: &Path, former: &[PathBuf]) -> Result<Found> {
    if !real_directory(directory_of(path))? || !real_directory(path)? {
        return Ok(Found::Nothing);
    }
    let mut entries = fs::read_dir(path).map_err(|error| refused(path, &error.to_string()))?;
    if entries.next().is_none() {
        return Ok(Found::Nothing);
    }
    let common = git::common_directory(project)?.canonicalize()?;
    if of_private_review(path, &common) {
        return Ok(Found::Stale);
    }
    classify(path, &common, former).map_err(|why| refused(path, &why))
}

/// Whether the baseline belongs to the private repository of a review, which may
/// be gone, and not to `common`.
fn of_private_review(path: &Path, common: &Path) -> bool {
    let state = directory_of(path).parent();
    let entry = entry_of(path).ok();
    let repository = entry.map(|entry| entry.repository);
    let other = repository.filter(|repository| !same_place(repository, common));
    other.is_some_and(|other| state.is_some_and(|state| Private::is_of(state, &other)))
}

/// Whether a directory is at `path`; anything else there is refused.
fn real_directory(path: &Path) -> Result<bool> {
    if !present(path).map_err(|error| refused(path, &error.to_string()))? {
        return Ok(false);
    }
    require_directory(path).map_err(|link| refused(path, &reason(link)))?;
    Ok(true)
}

fn refused(path: &Path, why: &str) -> Error {
    Error::Invalid(format!(
        "the project check baseline left {} untouched: {why}. Move or remove it, and the \
         next check continues",
        path.display()
    ))
}

fn reason(link: Link) -> String {
    match link {
        Link::Foreign(why) => why,
        _ => "it cannot be read".into(),
    }
}

/// `path` and `common` are canonical.
fn classify(path: &Path, common: &Path, former: &[PathBuf]) -> Examined<Found> {
    let admin = own_admin(path, common)?;
    let dot_git = match registered_checkout(&admin) {
        Ok(dot_git) => dot_git,
        // The whole entry is gone, not only unreadable.
        Err(link) if matches!(present(&admin), Ok(false)) => return stale(&admin, reason(link)),
        Err(link) => return Err(reason(link)),
    };
    let home = dot_git.parent().unwrap_or(&dot_git);
    if same_place(home, path) {
        return Ok(Found::Usable);
    }
    let elsewhere = format!("Git registers its worktree at {}", home.display());
    // Git would work on that checkout, whatever its path says.
    if in_place(home, &admin)? {
        return stale(&admin, elsewhere);
    }
    if former.iter().any(|former| former == home) || moved_by_hand(home)? {
        return Ok(Found::Usable);
    }
    Err(elsewhere)
}

/// The entry that the `.git` file leads to, in this project's repository.
fn own_admin(path: &Path, common: &Path) -> Examined<PathBuf> {
    let Entry { repository, admin } = entry_of(path).map_err(reason)?;
    match admin.file_name() {
        Some(name) if same_place(&repository, common) => Ok(common.join("worktrees").join(name)),
        _ => Err(leads_elsewhere(&admin)),
    }
}

/// Git names an entry `baseline`, or `baseline` with a number, after the
/// baseline's directory; an entry with another name is someone else's.
fn stale(admin: &Path, why: String) -> Examined<Found> {
    let own = admin
        .file_name()
        .and_then(|name| name.to_str()?.strip_prefix("baseline"))
        .is_some_and(|number| number.bytes().all(|byte| byte.is_ascii_digit()));
    if own { Ok(Found::Stale) } else { Err(why) }
}

fn same_place(found: &Path, canonical: &Path) -> bool {
    found.canonicalize().is_ok_and(|found| found == canonical)
}

/// Whether the checkout at `home` is there and its own `.git` file leads to `admin`.
fn in_place(home: &Path, admin: &Path) -> Examined<bool> {
    match entry_of(home) {
        Ok(entry) => Ok(same_place(&entry.admin, admin)),
        Err(Link::Foreign(_)) => Ok(false),
        Err(_) => Err(format!("{} cannot be read", home.display())),
    }
}

/// A state directory moved by hand leaves the entry naming the former place.
fn moved_by_hand(home: &Path) -> Examined<bool> {
    let there = present(home).map_err(|error| error.to_string())?;
    Ok(!there && home.ends_with(BASELINE))
}

/// Deletes the `.git` file last, so that after an interruption the directory is
/// still recognized, or empty.
fn empty_stale(path: &Path) -> Result<()> {
    let dot_git = path.join(".git");
    let entries = fs::read_dir(path).map_err(|error| failed("read", path, error))?;
    for entry in entries {
        let entry = entry.map_err(|error| failed("read", path, error))?.path();
        if entry != dot_git {
            remove(&entry)?;
        }
    }
    remove(&dot_git)
}

fn remove(path: &Path) -> Result<()> {
    let removed = if fs::symlink_metadata(path).is_ok_and(|found| found.is_dir()) {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    };
    removed.map_err(|error| failed("remove", path, error))
}

fn failed(action: &str, path: &Path, error: std::io::Error) -> Error {
    Error::Invalid(format!(
        "cannot create the project check baseline: could not {action} {}: {error}",
        path.display()
    ))
}
