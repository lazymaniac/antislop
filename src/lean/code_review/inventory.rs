//! The checks a review runs, collected from the sources that define them.

use super::brief::SIZE_CHECK;
use super::security::{PERFORMANCE_GATE, SECURITY_GATE, security_checks, with_security};
use super::{Reviewed, Topic};
use crate::config::review_risks::{code_review_use, effective, problem_of, shipped};
use crate::config::{CodeReviewUse, Config, RiskCheck, WorkKind};
use crate::lean::code_size::{Limits, Rule};
use crate::lean::tasks::{GATES, Gate};
use crate::lean::{prompts, risks, tasks};
use crate::{Result, hash};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[cfg(test)]
mod tests;

/// Where a check is defined.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Size,
    Command,
    Risk(WorkKind),
    Hygiene,
    Gate(WorkKind),
    /// A weakness that a security review looks for in the code.
    Security,
    /// A question about what the project depends on.
    Dependency,
}

impl Source {
    pub const NAMES: [&str; 7] = [
        "size",
        "command",
        "risk",
        "hygiene",
        "gate",
        "security",
        "dependency",
    ];

    /// The source without the kind of work a risk or a gate belongs to.
    pub fn name(self) -> &'static str {
        match self {
            Self::Size => "size",
            Self::Command => "command",
            Self::Risk(_) => "risk",
            Self::Hygiene => "hygiene",
            Self::Gate(_) => "gate",
            Self::Security => "security",
            Self::Dependency => "dependency",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub id: String,
    pub source: Source,
    pub text: String,
    /// False when the project configuration switched the check off.
    pub enabled: bool,
    /// The files it judges; reviews stored before it was known gave every
    /// check every file.
    #[serde(default)]
    pub used: CodeReviewUse,
}

impl Check {
    pub(super) fn new(id: String, source: Source, text: String) -> Self {
        Self {
            id,
            source,
            text,
            enabled: true,
            used: CodeReviewUse::All,
        }
    }
}

/// The checks that fit what is reviewed and what the review looks for,
/// including the ones the configuration switched off.
pub fn inventory(config: &Config, reviewed: Reviewed) -> Result<Vec<Check>> {
    let mut checks = match reviewed.topic {
        Topic::Quality => quality_checks(config)?,
        Topic::Security => security_checks(config),
        Topic::Both => with_security(quality_checks(config)?, config),
    };
    checks.retain(|check| reviewed.fits(check));
    Ok(checks)
}

fn quality_checks(config: &Config) -> Result<Vec<Check>> {
    let mut checks: Vec<Check> = size_checks(&config.code_size).collect();
    checks.extend(command_checks(&config.verification.commands));
    for kind in WorkKind::ALL {
        checks.extend(risk_checks(config, kind)?);
    }
    checks.extend(hygiene_checks());
    checks.extend(gate_checks());
    Ok(checks)
}

fn size_checks(limits: &Limits) -> impl Iterator<Item = Check> {
    Rule::ALL.into_iter().map(|rule| Check {
        enabled: limits.enabled,
        ..Check::new(size_id(rule), Source::Size, size_text(rule, limits))
    })
}

/// The id of the check of a size rule.
pub(super) fn size_id(rule: Rule) -> String {
    format!("size:{}", rule.name())
}

fn size_text(rule: Rule, limits: &Limits) -> String {
    match rule {
        Rule::FunctionLines => format!(
            prompts::template!(CHECK_FUNCTION_LINES),
            limit = limits.max_function_lines
        ),
        Rule::FileLines => format!(
            prompts::template!(CHECK_FILE_LINES),
            limit = limits.max_file_lines
        ),
        Rule::Nesting => format!(
            prompts::template!(CHECK_NESTING),
            limit = limits.max_nesting
        ),
        Rule::Parameters => format!(
            prompts::template!(CHECK_PARAMETERS),
            limit = limits.max_parameters
        ),
        Rule::Branches => format!(
            prompts::template!(CHECK_BRANCHES),
            limit = limits.max_branches
        ),
        Rule::TrailingSpaces => prompts::CHECK_TRAILING_SPACES.to_owned(),
    }
}

/// A command listed twice is one check, so that ids stay unique.
fn command_checks(commands: &[String]) -> impl Iterator<Item = Check> {
    let mut seen = HashSet::new();
    let distinct = commands.iter().filter(move |command| seen.insert(*command));
    distinct.map(|command| {
        let id = format!("cmd:{}", &hash(command)[..16]);
        Check::new(id, Source::Command, command.clone())
    })
}

/// The effective risks of one kind, then the shipped ones the project dropped.
fn risk_checks(config: &Config, kind: WorkKind) -> Result<Vec<Check>> {
    let texts = risks::try_effective_for_kind(config, kind)?.into_iter();
    let kept = effective(config, kind);
    let check = |(risk, (id, text)): (&RiskCheck, _)| Check {
        used: code_review_use(kind, risk),
        ..Check::new(id, Source::Risk(kind), text)
    };
    let mut checks: Vec<Check> = kept.iter().zip(texts).map(check).collect();
    let rows = shipped().get(&kind).into_iter().flatten();
    let rows = rows.zip(risks::default_for_kind(kind));
    let dropped = rows.filter(|(risk, _)| !kept.iter().any(|row| row.id == risk.id));
    checks.extend(dropped.map(|risk| Check {
        enabled: false,
        ..check(risk)
    }));
    Ok(checks)
}

/// The size of the code is left out: the size checks report the same places.
fn hygiene_checks() -> impl Iterator<Item = Check> {
    let obligations = tasks::hygiene_obligations().into_iter();
    let judged = obligations.filter(|(id, _)| id != SIZE_CHECK);
    judged.map(|(id, text)| Check {
        used: hygiene_use(&id),
        ..Check::new(id, Source::Hygiene, text)
    })
}

/// Imports are a matter of style, so they are judged only while the code is
/// being changed. Documents hold text to follow as well as code does.
fn hygiene_use(id: &str) -> CodeReviewUse {
    match id {
        "H001" => CodeReviewUse::Change,
        tasks::CONTEXT_CHECK => CodeReviewUse::All,
        _ => CodeReviewUse::Code,
    }
}

fn gate_checks() -> impl Iterator<Item = Check> {
    GATES.iter().map(|gate| {
        let id = format!("gate:{}", gate.id);
        Check {
            used: CodeReviewUse::Code,
            ..Check::new(id, Source::Gate(gate.kind), gate_text(gate).to_owned())
        }
    })
}

/// A gate of a task is told what to do to the code; here it judges the code.
fn gate_text(gate: &Gate) -> &'static str {
    match gate.kind {
        WorkKind::CodeQuality => prompts::CODE_QUALITY_GATE_CHECK,
        WorkKind::Testing => prompts::TESTING_GATE_CHECK,
        WorkKind::SecurityPerformance => prompts::SECURITY_PERFORMANCE_GATE_CHECK,
        _ => gate.focus,
    }
}

/// What a check is called where it is listed.
pub fn check_title(id: &str, source: Option<Source>, text: &str) -> String {
    match source {
        Some(Source::Risk(_) | Source::Security | Source::Dependency) => {
            format!("{id} {}", problem_of(text))
        }
        Some(Source::Hygiene) => format!("{id} {text}"),
        Some(Source::Command) => text.to_owned(),
        Some(Source::Size) => size_title(id),
        Some(Source::Gate(_)) => gate_title(id),
        None => id.to_owned(),
    }
}

/// `size:function_lines` reads as "Function lines".
fn size_title(id: &str) -> String {
    let name = id.trim_start_matches("size:").replace('_', " ");
    let mut letters = name.chars();
    let first = letters.next().map(|first| first.to_ascii_uppercase());
    first.into_iter().chain(letters).collect()
}

fn gate_title(id: &str) -> String {
    match id {
        SECURITY_GATE => return prompts::SECURITY_AUDIT_TITLE.to_owned(),
        PERFORMANCE_GATE => return prompts::PERFORMANCE_AUDIT_TITLE.to_owned(),
        _ => {}
    }
    let name = id.trim_start_matches("gate:");
    let known = GATES.iter().find(|gate| gate.id == name);
    known.map_or_else(|| id.to_owned(), |gate| gate.title.to_owned())
}
