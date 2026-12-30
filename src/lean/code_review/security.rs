//! The checks of a security review. The weaknesses follow the OWASP Top 10 and
//! the CWE Top 25; each question is asked once.

use super::{Check, Source, manifests::ecosystem_of};
use crate::config::review_risks::{code_review_use, effective, render_check, shipped};
use crate::config::{CodeReviewUse, Config, RiskCheck, WorkKind};
use crate::lean::prompts;
use std::collections::HashSet;

/// The check that follows the code of the whole scope across its files.
pub(super) const SECURITY_GATE: &str = "gate:security";
/// What is left of the gate for security and performance beside it.
pub(super) const PERFORMANCE_GATE: &str = "gate:performance";
const KIND: WorkKind = WorkKind::SecurityPerformance;
/// Secrets are written down in documents as well.
const SECRETS: &str = "S008";
/// The checks whose findings ask for a newer version: a dependency that is
/// behind, and one that is known to be unsafe.
pub const UPGRADE_CHECKS: [&str; 2] = ["D001", "D002"];

/// The shipped risks that the weaknesses and the dependency checks ask about.
const ASKED_ANYWAY: [&str; 9] = [
    "R051", "R052", "R053", "R054", "R055", "R056", "R058", "R061", "R416",
];

/// The id of a check, the problem and how to look for it.
type Asked = (&'static str, &'static str, &'static str);

const WEAKNESSES: [Asked; 14] = [
    (
        "S001",
        "Somebody can read or change what is not theirs: a check of who asks is missing, comes too late or trusts what the caller sent.",
        "For every way in (route, command, message, job, tool), find where the caller's right to this one object and this action is checked, before any effect. An id from the request is no proof of ownership.",
    ),
    (
        "S002",
        "Sign-in, tokens or sessions can be forged, guessed, replayed or kept alive.",
        "Check how passwords are stored and compared, what of a token is verified (signature, algorithm, issuer, audience, expiry), when a session is renewed and ended, and how a reset or an invitation is proven.",
    ),
    (
        "S003",
        "Outside data becomes part of a query, a command or code.",
        "Trace outside data to SQL and other queries, shells, program arguments (also one that starts with `-`), templates, expressions and dynamic code. It has to be passed as a parameter, not joined into text.",
    ),
    (
        "S004",
        "A web page runs or obeys what somebody else wrote: script injection, a forged request, an open redirect or too open cross-origin rules.",
        "Check how data is escaped for the place where it lands (HTML, attribute, URL, script), what proves that a changing request comes from the own page, where redirects may lead, and which origins may read answers with credentials.",
    ),
    (
        "S005",
        "A path from outside reaches a file it must not, or a file is created where others can read or swap it.",
        "Check paths, names in archives and uploads for `..`, absolute paths and links before they are used, and the place, name and permissions of temporary and secret files.",
    ),
    (
        "S006",
        "The program fetches an address that somebody else chose, or talks without checking who answers.",
        "Check which hosts, schemes, redirects and private addresses a URL from outside may reach, and that certificates and host names are verified.",
    ),
    (
        "S007",
        "Untrusted data is parsed by something that can run code, read files or be driven to use endless time or memory.",
        "Look at deserializers, XML entities, archives, merging of objects and regular expressions that outside data reaches, and at what limits them.",
    ),
    (
        SECRETS,
        "A secret or personal data is in the files, or gets into a log, an error, an address, a process argument or a report.",
        "Look for keys, tokens, passwords and data about people in code, tests, examples, configuration and documents, and follow secrets to every place where the code writes them. Never repeat a secret in a finding: name its place and kind.",
    ),
    (
        "S009",
        "Cryptography is weak or used wrongly.",
        "Check algorithms and modes, key lengths, reused or fixed nonces and salts, encryption without a check that the data is unchanged, comparison of secrets that stops at the first difference, and random values for secrets that do not come from a secure source.",
    ),
    (
        "S010",
        "What was checked can change before it is used.",
        "Look for a right, a balance, a file or a name that is checked in one step and used in another, while a second request or program can act in between.",
    ),
    (
        "S011",
        "A caller who is not trusted can exhaust the program or try without end.",
        "Check for limits on the size of input, the number of items, time, memory, open connections, stored data and attempts to sign in, wherever outside data decides how much work is done.",
    ),
    (
        "S012",
        "Memory is read or written wrongly, or a number overflows and then decides a size or a right.",
        "In C, C++, `unsafe` and foreign-function code, check sizes, indexes, lifetimes and format strings. In all code, check conversions and sums of outside numbers that become a length, an index or a price.",
    ),
    (
        "S013",
        "The program or its delivery is open by default.",
        "Check default passwords, debug modes, addresses it listens on, missing protection of headers and cookies, containers that run as root, and rights and secrets that build and release steps get, also for changes from strangers.",
    ),
    (
        "S014",
        "Content from outside steers a language model, or what the model answers is trusted.",
        "Where the code passes outside content to a model, check that it is kept apart from instructions, which tools and data the model can reach, and that its answer is treated as outside data.",
    ),
];

const DEPENDENCIES: [Asked; 3] = [
    (
        UPGRADE_CHECKS[0],
        "A dependency is behind its newest stable release.",
        "Compare every direct dependency, build tool, base image and build action with the newest stable release that the registry names now; what you remember is out of date. A release before its final version does not count. Name the dependency, the version in use and the newest one. The severity is `low` when the requirement already admits the newest release and `medium` when the requirement has to be raised.",
    ),
    (
        UPGRADE_CHECKS[1],
        "A dependency has a published security advisory, was withdrawn or is no longer maintained.",
        "Look up every version in the lock file, also those that other dependencies bring in, in an advisory database. Name the advisory, the versions it affects, the first version without it and the direct dependency that brings it in. Take the severity from the advisory and say in `evidence` whether this project reaches the affected code.",
    ),
    (
        "D003",
        "A dependency can change without anybody noticing, or comes from a place nobody checks.",
        "Look for a missing or outdated lock file, versions left open in what is delivered, sources other than the usual registry, build actions and images named by something that can move, downloads without a checksum, and install scripts that nobody needs.",
    ),
];

/// The checks of a security review: the weaknesses, what the project itself
/// asks about security, the path through the whole scope, and the dependencies.
pub(super) fn security_checks(config: &Config) -> Vec<Check> {
    let mut checks: Vec<Check> = WEAKNESSES.iter().map(weakness).collect();
    checks.extend(own_checks(config));
    checks.push(Check {
        used: CodeReviewUse::Code,
        ..Check::new(
            SECURITY_GATE.into(),
            Source::Gate(KIND),
            prompts::SECURITY_GATE_CHECK.into(),
        )
    });
    checks.extend(DEPENDENCIES.iter().map(|asked| Check {
        used: CodeReviewUse::Code,
        ..check(asked, Source::Dependency)
    }));
    checks
}

/// The checks of a review for quality and security in one, each question once.
/// A risk that the project worded anew stays beside the weaknesses.
pub(super) fn with_security(mut checks: Vec<Check>, config: &Config) -> Vec<Check> {
    let shipped = shipped().get(&KIND).into_iter().flatten().map(render_check);
    let repeated: HashSet<(String, String)> = shipped
        .filter(|(id, _)| ASKED_ANYWAY.contains(&id.as_str()))
        .collect();
    checks.retain(|check| !repeated.contains(&(check.id.clone(), check.text.clone())));
    let combined = |check: &&mut Check| check.source == Source::Gate(KIND);
    for gate in checks.iter_mut().filter(combined) {
        gate.id = PERFORMANCE_GATE.into();
        gate.text = prompts::PERFORMANCE_GATE_CHECK.into();
    }
    let known: HashSet<String> = checks.iter().map(|check| check.id.clone()).collect();
    let added = security_checks(config).into_iter();
    checks.extend(added.filter(|check| !known.contains(&check.id)));
    checks
}

fn weakness(asked: &Asked) -> Check {
    let used = match asked.0 {
        SECRETS => CodeReviewUse::All,
        _ => CodeReviewUse::Code,
    };
    Check {
        used,
        ..check(asked, Source::Security)
    }
}

fn check(&(id, problem, detect): &Asked, source: Source) -> Check {
    let (id, text) = render_check(&RiskCheck {
        id: id.into(),
        problem: problem.into(),
        detect: detect.into(),
        code_review: None,
    });
    Check::new(id, source, text)
}

/// The risks of this kind that the project wrote or worded anew. The shipped
/// ones ask about speed as well, and what they ask about security is among the
/// weaknesses.
fn own_checks(config: &Config) -> Vec<Check> {
    let known = shipped().get(&KIND).map_or(&[][..], Vec::as_slice);
    let risks = effective(config, KIND).into_iter();
    let own = risks.filter(|risk| !known.contains(risk));
    own.map(|risk| {
        let (id, text) = render_check(&risk);
        Check {
            used: code_review_use(KIND, &risk),
            ..Check::new(id, Source::Risk(KIND), text)
        }
    })
    .collect()
}

/// What an agent is told about the package manager of its manifests.
pub(super) fn tools_text<'a>(paths: impl Iterator<Item = &'a str>) -> String {
    let mut known = Vec::new();
    for ecosystem in paths.filter_map(ecosystem_of) {
        if !known.contains(&ecosystem) {
            known.push(ecosystem);
        }
    }
    let lines = known
        .iter()
        .map(|ecosystem| format!("- {}: {}", ecosystem.name, ecosystem.tools));
    lines.collect::<Vec<_>>().join("\n")
}
