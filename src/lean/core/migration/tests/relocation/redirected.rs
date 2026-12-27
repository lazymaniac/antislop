//! A checkout whose `.git` file was redirected: the migration starts no Git
//! command there that runs a program another repository's configuration names.
use super::*;

const CHECKOUT: &str = "redirected";

/// An executable script that only marks that it ran, then runs `rest`.
fn program(script: &Path, rest: &str) -> PathBuf {
    let marker = script.with_extension("ran");
    let text = format!("#!/bin/sh\n: > '{}'\n{rest}", marker.display());
    fs::write(script, text).unwrap();
    fs::set_permissions(script, fs::Permissions::from_mode(0o755)).unwrap();
    marker
}

fn configure(fixture: &Fixture, file: &Path, key: &str, value: &Path) {
    let file = file.to_str().unwrap();
    let args = ["config", "--file", file, key, value.to_str().unwrap()];
    git::ok(&fixture.root, &args).unwrap();
}

/// Names a fsmonitor and a clean filter in `config` and returns their markers.
fn name_programs(fixture: &Fixture, config: &Path) -> [PathBuf; 2] {
    let fsmonitor = fixture.root.join("fsmonitor.sh");
    let filter = fixture.root.join("filter.sh");
    let markers = [program(&fsmonitor, ""), program(&filter, "exec cat\n")];
    let attributes = fixture.root.join("attributes");
    fs::write(&attributes, "* filter=mark\n").unwrap();
    configure(fixture, config, "core.fsmonitor", &fsmonitor);
    configure(fixture, config, "filter.mark.clean", &filter);
    configure(fixture, config, "core.attributesFile", &attributes);
    markers
}

/// Every file below `directory`; an unreadable one has no contents.
fn contents(directory: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let files = test_support::files_below(directory).into_iter();
    files
        .map(|path| (path.clone(), fs::read(path).ok()))
        .collect()
}

/// Where the redirected `.git` file leads Git, and the programs named there.
struct Planted {
    repository: PathBuf,
    entry: PathBuf,
    markers: [PathBuf; 2],
}

impl Planted {
    fn reason(&self) -> String {
        format!(
            "its .git file leads to {}, which is not part of this project's repository",
            self.entry.display()
        )
    }
}

/// A clone of the project with an entry for a checkout named like the redirected
/// one, registered at `registered`.
fn planted_clone(fixture: &Fixture, registered: &Path) -> Planted {
    let elsewhere = fixture.root.join("elsewhere");
    let project = fixture.project.to_str().unwrap();
    fs::create_dir(&elsewhere).unwrap();
    git::ok(&elsewhere, &["clone", "--quiet", project, "project"]).unwrap();
    let clone = elsewhere.join("project");
    let spare = elsewhere.join(CHECKOUT);
    git::add_worktree(&clone, &spare, "spare", &fixture.commit).unwrap();
    let repository = clone.join(".git");
    let entry = repository.join("worktrees").join(CHECKOUT);
    let registered = registered.join(".git");
    fs::write(entry.join("gitdir"), registered.to_str().unwrap()).unwrap();
    let markers = name_programs(fixture, &repository.join("config"));
    Planted {
        repository,
        entry,
        markers,
    }
}

/// Dirty checkouts `ordinary` and `redirected` under a renamed state directory,
/// with a fsmonitor in the project's own configuration.
struct Scene {
    fixture: Fixture,
    former: PathBuf,
    ordinary: Vec<String>,
    project_marker: PathBuf,
}

impl Scene {
    fn new() -> Self {
        let mut fixture = Fixture::new(1);
        let ordinary = work(&dirty_checkout(&fixture, "worktrees", "ordinary"));
        dirty_checkout(&fixture, "worktrees", CHECKOUT);
        let former = rename_state(&mut fixture);
        let script = fixture.root.join("project.sh");
        let project_marker = program(&script, "");
        let config = fixture.project.join(".git/config");
        configure(&fixture, &config, "core.fsmonitor", &script);
        Self {
            fixture,
            former: former.join("worktrees").join(CHECKOUT),
            ordinary,
            project_marker,
        }
    }

    fn checkout(&self) -> PathBuf {
        self.fixture.worktree(CHECKOUT)
    }

    fn redirect(&self, target: &Path) {
        let link = format!("gitdir: {}\n", target.display());
        fs::write(self.checkout().join(".git"), link).unwrap();
    }

    /// Migrates and checks that only the ordinary checkout was worked on.
    fn migrate_around_redirected(&self, planted: &Planted) {
        let unchanged = || (contents(&self.checkout()), contents(&planted.repository));
        let before = unchanged();
        let _ = fs::remove_file(&self.project_marker);

        let reports = self.fixture.migrate();

        for marker in &planted.markers {
            assert!(!marker.exists(), "{}", marker.display());
        }
        assert!(
            self.project_marker.exists(),
            "the project's own did not run"
        );
        let (checkout, reason) = (self.checkout(), planted.reason());
        let shown = format!("left {} untouched: {reason}", checkout.display());
        let texts: Vec<_> = reports.into_iter().map(|report| report.text).collect();
        assert!(texts.contains(&shown), "{texts:?}");
        assert!(pending(&self.fixture).is_empty());
        assert_eq!(unchanged(), before);
        assert_checkout(&self.fixture.worktree("ordinary"), &self.ordinary);
    }

    /// Shows that the programs would have run.
    fn assert_status_runs(&self, planted: &Planted) {
        git::ok(&self.checkout(), &["status", "--porcelain"]).unwrap();
        for marker in &planted.markers {
            assert!(marker.exists(), "{}", marker.display());
        }
    }
}

#[test]
fn a_checkout_redirected_to_another_repository_is_left_untouched() {
    for names_current in [false, true] {
        let scene = Scene::new();
        let registered = match names_current {
            true => scene.checkout(),
            false => scene.former.clone(),
        };
        let planted = planted_clone(&scene.fixture, &registered);
        scene.redirect(&planted.entry);

        scene.migrate_around_redirected(&planted);

        scene.assert_status_runs(&planted);
    }
}

#[test]
fn an_unreadable_planted_registration_runs_nothing() {
    let scene = Scene::new();
    let planted = planted_clone(&scene.fixture, &scene.checkout());
    scene.redirect(&planted.entry);
    let registration = planted.entry.join("gitdir");
    fs::set_permissions(&registration, fs::Permissions::from_mode(0o000)).unwrap();

    scene.migrate_around_redirected(&planted);

    scene.assert_status_runs(&planted);
}

#[test]
fn a_link_is_followed_as_git_follows_it() {
    let scene = Scene::new();
    let planted = planted_clone(&scene.fixture, &scene.former);
    let root = &scene.fixture.root;
    fs::create_dir(root.join("elsewhere/below")).unwrap();
    symlink(root.join("elsewhere/below"), root.join("hop")).unwrap();
    // Shortened as text, this names the project's own entry.
    scene.redirect(&root.join("hop/../project/.git/worktrees").join(CHECKOUT));

    scene.migrate_around_redirected(&planted);

    scene.assert_status_runs(&planted);
}

#[test]
fn trailing_white_space_belongs_to_the_linked_path() {
    let scene = Scene::new();
    let planted = planted_clone(&scene.fixture, &scene.former);
    let entries = scene.fixture.project.join(".git/worktrees");
    let spaced = entries.join(format!("{CHECKOUT} "));
    symlink(&planted.entry, &spaced).unwrap();
    scene.redirect(&spaced);

    scene.migrate_around_redirected(&planted);

    scene.assert_status_runs(&planted);
}

/// An entry outside the project's repository that names it in `commondir`, so
/// that Git takes the programs from the entry's own `config.worktree`.
fn planted_outside(fixture: &Fixture, registered: &Path) -> Planted {
    let own = fixture.project.join(".git");
    let repository = fixture.root.join("elsewhere");
    let entry = repository.join("worktrees").join(CHECKOUT);
    fs::create_dir_all(&entry).unwrap();
    for file in ["HEAD", "index"] {
        let kept = own.join("worktrees").join(CHECKOUT).join(file);
        fs::copy(kept, entry.join(file)).unwrap();
    }
    fs::write(entry.join("commondir"), own.to_str().unwrap()).unwrap();
    let registered = registered.join(".git");
    fs::write(entry.join("gitdir"), registered.to_str().unwrap()).unwrap();
    // Read by `entry_of`, which takes the entry's grandparent for the repository.
    fs::write(repository.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    let config = own.join("config");
    configure(
        fixture,
        &config,
        "extensions.worktreeConfig",
        Path::new("true"),
    );
    let markers = name_programs(fixture, &entry.join("config.worktree"));
    Planted {
        repository,
        entry,
        markers,
    }
}

#[test]
fn an_entry_planted_outside_the_repository_it_names_runs_nothing() {
    let scene = Scene::new();
    let planted = planted_outside(&scene.fixture, &scene.former);
    scene.redirect(&planted.entry);

    scene.migrate_around_redirected(&planted);

    scene.assert_status_runs(&planted);
}

#[test]
fn a_damaged_entry_waits_and_is_not_taken_for_another_repository() {
    let mut fixture = Fixture::new(1);
    dirty_checkout(&fixture, "worktrees", "damaged");
    rename_state(&mut fixture);
    let damaged = fixture.worktree("damaged");
    fs::remove_file(admin(&damaged).join("commondir")).unwrap();

    let reports = fixture.migrate();

    assert_eq!(pending(&fixture), [damaged.to_str().unwrap()]);
    let text = &reports[0].text;
    assert!(
        text.contains("still needs its Git link repaired: git rev-parse"),
        "{text}"
    );
}

/// A renamed state directory whose checkout already waits for its repair, in a
/// project that also holds an entry only the prune guard keeps.
struct Waiting {
    fixture: Fixture,
    former: PathBuf,
    before: Vec<String>,
    gone: PathBuf,
}

impl Waiting {
    fn new() -> Self {
        let mut fixture = Fixture::new(1);
        let before = work(&dirty_checkout(&fixture, "worktrees", CHECKOUT));
        let gone = fixture.root.join("gone");
        git::add_worktree(&fixture.project, &gone, "gone", &fixture.commit).unwrap();
        fs::remove_dir_all(&gone).unwrap();
        let former = rename_state(&mut fixture).join("worktrees").join(CHECKOUT);
        let checkout = fixture.worktree(CHECKOUT);
        refuse_repair(&checkout, true);
        drop(Core::open(&fixture.state, config()).unwrap());
        refuse_repair(&checkout, false);
        assert_eq!(pending(&fixture), [checkout.to_str().unwrap()]);
        Self {
            fixture,
            former,
            before,
            gone,
        }
    }

    /// Starts and checks that the checkout is reported and still waited for.
    fn start_redirected(&self, planted: &Planted, entry: &Path) {
        let fixture = &self.fixture;
        let checkout = fixture.worktree(CHECKOUT);

        let core = Core::open(&fixture.state, config()).unwrap();

        for marker in &planted.markers {
            assert!(!marker.exists(), "{}", marker.display());
        }
        let (path, reason) = (checkout.display(), planted.reason());
        let start = format!("{path} still needs its Git link repaired: {reason}");
        let shown = notices(&core, &fixture.conversation);
        assert!(
            shown.iter().any(|text| text.starts_with(&start)),
            "{shown:?}"
        );
        assert_eq!(pending(fixture), [checkout.to_str().unwrap()]);
        prune_worktrees(&core.store, &fixture.project).unwrap();
        assert!(entry.join("index").exists(), "the entry was pruned");
        assert!(git::is_registered_worktree(&fixture.project, &self.gone).unwrap());
    }
}

#[test]
fn a_pending_repair_redirected_between_starts_waits_for_its_own_link() {
    let waiting = Waiting::new();
    let fixture = &waiting.fixture;
    let checkout = fixture.worktree(CHECKOUT);
    let link = fs::read(checkout.join(".git")).unwrap();
    let entry = admin(&checkout);
    let planted = planted_clone(fixture, &waiting.former);
    let redirected = format!("gitdir: {}\n", planted.entry.display());
    fs::write(checkout.join(".git"), redirected).unwrap();

    waiting.start_redirected(&planted, &entry);

    fs::write(checkout.join(".git"), link).unwrap();
    let core = Core::open(&fixture.state, config()).unwrap();
    assert!(pending(fixture).is_empty());
    assert_checkout(&checkout, &waiting.before);
    drop(core);
}
