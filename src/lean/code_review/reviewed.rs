//! What a review looks at, which decides the checks that fit it.

use super::manifests::ecosystem_of;
use super::{Check, Scope, ScopeFile, Source, Topic};
use crate::config::CodeReviewUse;
use crate::lean::code_size;

/// A `.txt` file that a build reads holds no text to judge as writing.
const BUILD_LISTS: [&str; 3] = ["cmakelists", "requirements", "constraints"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reviewed {
    change: bool,
    code: bool,
    documents: bool,
    /// Whether a file names dependencies.
    manifests: bool,
    /// What the review looks for.
    pub(super) topic: Topic,
}

impl Reviewed {
    pub fn new(scope: &Scope, files: &[ScopeFile]) -> Self {
        let documents = files.iter().filter(|file| is_document(&file.path)).count();
        Self {
            change: scope.is_change(),
            code: files.is_empty() || documents < files.len(),
            documents: documents > 0,
            manifests: files.iter().any(|file| ecosystem_of(&file.path).is_some()),
            topic: Topic::Everything,
        }
    }

    pub fn about(self, topic: Topic) -> Self {
        Self { topic, ..self }
    }

    /// Whether a check has anything to judge.
    pub(super) fn fits(self, check: &Check) -> bool {
        self.holds(check.used) && (check.source != Source::Dependency || self.manifests)
    }

    fn holds(self, used: CodeReviewUse) -> bool {
        let held = self.code && used.concerns(false) || self.documents && used.concerns(true);
        held && (self.change || used != CodeReviewUse::Change)
    }
}

pub(super) fn is_document(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let name = name.to_ascii_lowercase();
    let build_list =
        name.ends_with(".txt") && BUILD_LISTS.iter().any(|list| name.starts_with(list));
    code_size::is_document(path) && !build_list
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(paths: &[&str]) -> Vec<ScopeFile> {
        let file = |path: &&str| ScopeFile::new(path, 1, "x");
        paths.iter().map(file).collect()
    }

    #[test]
    fn a_check_fits_when_the_scope_holds_what_it_judges() {
        use CodeReviewUse::{All, Change, Code, Documents, Never};
        let code = files(&["a.rs", "Cargo.toml", "LICENSE"]);
        let documents = files(&["README.md", "docs/a.rst"]);
        let both = [code.clone(), documents.clone()].concat();
        let commit = Scope::Commit("c1".into());
        for (scope, files, fitting) in [
            (&Scope::Project, &code, vec![Code, All]),
            (&Scope::Project, &documents, vec![Documents, All]),
            (&Scope::Project, &both, vec![Code, Documents, All]),
            (&commit, &code, vec![Code, Change, All]),
            (&commit, &documents, vec![Documents, All]),
            (&Scope::Project, &Vec::new(), vec![Code, All]),
        ] {
            let reviewed = Reviewed::new(scope, files);
            let uses = [Never, Code, Change, Documents, All].into_iter();
            let found: Vec<_> = uses.filter(|used| reviewed.holds(*used)).collect();
            assert_eq!(found, fitting, "{scope} {files:?}");
        }
    }

    #[test]
    fn a_list_that_a_build_reads_is_no_document() {
        for path in [
            "src/CMakeLists.txt",
            "requirements-dev.txt",
            "constraints.txt",
        ] {
            assert!(!is_document(path), "{path}");
        }
        for path in ["notes.txt", "docs/requirements.md"] {
            assert!(is_document(path), "{path}");
        }
    }
}
