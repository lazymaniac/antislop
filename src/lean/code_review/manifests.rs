//! The files that name a project's dependencies, by package manager, and how to
//! ask each one what is behind.

/// The most manifests that one agent looks through.
pub const PART_MANIFESTS: usize = 10;

#[derive(Debug, PartialEq, Eq)]
pub struct Ecosystem {
    pub name: &'static str,
    /// Names of files; `*` stands for any text at the start or the end.
    files: &'static [&'static str],
    /// How to list newer releases and advisories.
    pub tools: &'static str,
}

const ECOSYSTEMS: &[Ecosystem] = &[
    Ecosystem {
        name: "Cargo",
        files: &["Cargo.toml"],
        tools: "`cargo update --dry-run --verbose` lists what is behind; `(available: …)` names a release that the requirement in the manifest keeps out. `cargo audit`, where it is installed, reads the lock file. The registry answers at https://index.crates.io.",
    },
    Ecosystem {
        name: "npm",
        files: &["package.json"],
        tools: "Use the package manager whose lock file is there: `npm outdated --json` and `npm audit --json --package-lock-only`, `pnpm outdated --format json` and `pnpm audit --json`, or `yarn npm audit --json`. `npm view NAME version` gives the newest release of one package.",
    },
    Ecosystem {
        name: "Python",
        files: &[
            "pyproject.toml",
            "requirements*",
            "constraints*",
            "setup.py",
            "setup.cfg",
            "Pipfile",
        ],
        tools: "`uv tree --outdated` or `poetry show --outdated` for a project with their lock file, else https://pypi.org/pypi/NAME/json for each package. `pip-audit`, where it is installed, finds advisories.",
    },
    Ecosystem {
        name: "Go",
        files: &["go.mod"],
        tools: "`go list -u -m -json all` lists newer releases of the same major version; look for a module path with a higher `/vN` too. `govulncheck ./...`, where it is installed, finds advisories.",
    },
    Ecosystem {
        name: "Maven",
        files: &["pom.xml"],
        tools: "`mvn -q versions:display-dependency-updates versions:display-plugin-updates versions:display-property-updates`, with `./mvnw` where the project has it. The registry answers at https://repo1.maven.org/maven2 with `maven-metadata.xml`.",
    },
    Ecosystem {
        name: "Gradle",
        files: &[
            "build.gradle",
            "build.gradle.kts",
            "settings.gradle",
            "settings.gradle.kts",
            "*.versions.toml",
            "gradle-wrapper.properties",
        ],
        tools: "`./gradlew dependencyUpdates` where the project has that plugin, else `maven-metadata.xml` of each artifact at https://repo1.maven.org/maven2 or https://plugins.gradle.org/m2. https://services.gradle.org/versions/current names the newest Gradle.",
    },
    Ecosystem {
        name: "Bundler",
        files: &["Gemfile", "*.gemspec"],
        tools: "`bundle outdated --parseable`, and `bundle audit check --update` where it is installed. https://rubygems.org/api/v1/gems/NAME.json gives the newest release of one gem.",
    },
    Ecosystem {
        name: "Composer",
        files: &["composer.json"],
        tools: "`composer outdated --direct --locked --format=json` and `composer audit --locked --format=json`.",
    },
    Ecosystem {
        name: "NuGet",
        files: &[
            "*.csproj",
            "*.fsproj",
            "*.vbproj",
            "Directory.Packages.props",
            "packages.config",
        ],
        tools: "`dotnet list package --outdated --format json` and `dotnet list package --vulnerable --include-transitive --format json`.",
    },
    Ecosystem {
        name: "Swift",
        files: &["Package.swift"],
        tools: "`git ls-remote --tags URL` for each package, compared with the requirement and with `Package.resolved`.",
    },
    Ecosystem {
        name: "Dart",
        files: &["pubspec.yaml"],
        tools: "`dart pub outdated --json`.",
    },
    Ecosystem {
        name: "Hex",
        files: &["mix.exs"],
        tools: "`mix hex.outdated --all`, and `mix hex.audit` for packages that were withdrawn.",
    },
    Ecosystem {
        name: "container images",
        files: &[
            "Dockerfile*",
            "*.dockerfile",
            "Containerfile",
            "compose.y*",
            "docker-compose*",
        ],
        tools: "Ask the registry of each image for its tags, for Docker Hub https://hub.docker.com/v2/repositories/library/NAME/tags. A newer release line counts, and so does the end of support of the one in use.",
    },
    Ecosystem {
        name: "GitHub Actions",
        files: &["action.yml", "action.yaml"],
        tools: "`git ls-remote --tags https://github.com/OWNER/REPO` for each `uses:`. An action named by a commit is behind when a newer release has another commit.",
    },
];

const WORKFLOWS: &str = ".github/workflows/";

/// The package manager that reads the file, if it names dependencies.
pub fn ecosystem_of(path: &str) -> Option<&'static Ecosystem> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let workflow = path.starts_with(WORKFLOWS) || path.contains(&format!("/{WORKFLOWS}"));
    let named = |ecosystem: &&Ecosystem| match workflow {
        true => ecosystem.name == "GitHub Actions",
        false => ecosystem.files.iter().any(|file| is_named(name, file)),
    };
    ECOSYSTEMS.iter().find(named)
}

fn is_named(name: &str, pattern: &str) -> bool {
    match (pattern.strip_prefix('*'), pattern.strip_suffix('*')) {
        (Some(end), _) => name.ends_with(end),
        (_, Some(start)) => name.starts_with(start),
        _ => name == pattern,
    }
}

/// The manifests among `paths`, those of one package manager together, in
/// groups that one agent looks through.
pub fn manifest_groups<'a>(paths: impl Iterator<Item = &'a str>) -> Vec<Vec<&'a str>> {
    let found: Vec<(&str, &Ecosystem)> = paths
        .filter_map(|path| Some((path, ecosystem_of(path)?)))
        .collect();
    let mut groups = Vec::new();
    for ecosystem in ECOSYSTEMS {
        let own = found.iter().filter(|(_, other)| *other == ecosystem);
        let own: Vec<&str> = own.map(|(path, _)| *path).collect();
        groups.extend(own.chunks(PART_MANIFESTS).map(<[&str]>::to_vec));
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(path: &str) -> Option<&'static str> {
        ecosystem_of(path).map(|ecosystem| ecosystem.name)
    }

    #[test]
    fn a_manifest_is_known_by_its_name_in_any_directory() {
        for (path, expected) in [
            ("Cargo.toml", Some("Cargo")),
            ("crates/a/Cargo.toml", Some("Cargo")),
            ("requirements-dev.txt", Some("Python")),
            ("gradle/libs.versions.toml", Some("Gradle")),
            ("src/App/App.csproj", Some("NuGet")),
            ("Dockerfile.release", Some("container images")),
            (".github/workflows/ci.yml", Some("GitHub Actions")),
            ("sub/.github/workflows/ci.yml", Some("GitHub Actions")),
            ("Cargo.lock", None),
            ("ci.yml", None),
            ("docs/package.json.md", None),
        ] {
            assert_eq!(name(path), expected, "{path}");
        }
    }

    #[test]
    fn each_group_holds_a_limited_number_of_manifests_of_one_package_manager() {
        let crates: Vec<String> = (0..PART_MANIFESTS + 1)
            .map(|number| format!("crates/{number}/Cargo.toml"))
            .collect();
        let mut paths = vec!["web/package.json", "src/lib.rs"];
        paths.extend(crates.iter().map(String::as_str));

        let groups = manifest_groups(paths.into_iter());

        let sizes: Vec<usize> = groups.iter().map(Vec::len).collect();
        assert_eq!(sizes, [PART_MANIFESTS, 1, 1]);
        assert_eq!(groups[2], ["web/package.json"]);
    }
}
