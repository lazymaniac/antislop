//! The risks a reviewer has to rule out. A risk is one check, for which the
//! reviewer must report a status. antislop ships a list per kind of work, and
//! the user can write more. The settings say which kind of work has which of
//! them; without a word a shipped check is for the kind it is listed under.
//!
//! The list a task is first reviewed with is its selection. It is stored with
//! the task (pinned), so that later reviews ask the same. Admission is the check
//! a list has to pass before it may be pinned. An older pin stays readable even
//! when it would not pass today.

use super::{CodeReviewUse, Config, OwnCheck, RiskCheck, WorkKind};
use crate::lean::tasks::{is_hygiene_obligation_id, work_kind_name};
use crate::{Error, Result, require};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

/// How long the parts of an own check may get, in bytes.
const MAX_ID_BYTES: usize = 16;
const MAX_TEXT_BYTES: usize = 256;
/// Initial aggregate admission budget for one effective kind/selection.
/// Both the actual JSON encoding and the rendered prompt contribution must
/// fit. This is intentionally far below the 64 MiB MCP gateway BODY limit;
/// `validate_review_transport` in `lean/mcp/tools.rs` computes what is left.
pub(crate) const MAX_RISK_SELECTION_BYTES: usize = 1024 * 1024;
/// Review results may contain this much discretionary content in addition
/// to the minimum coverage required by all obligations.
pub(crate) const DISCRETIONARY_REVIEW_RESULT_BYTES: usize = 256 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShippedCatalog {
    review_risks: BTreeMap<WorkKind, Vec<RiskCheck>>,
}

/// The immutable rows embedded in `review_risks.toml`, in source order per
/// kind. No project-specific effective catalog is cached here.
pub(crate) fn shipped() -> &'static BTreeMap<WorkKind, Vec<RiskCheck>> {
    static DEFAULTS: OnceLock<BTreeMap<WorkKind, Vec<RiskCheck>>> = OnceLock::new();
    DEFAULTS.get_or_init(|| {
        let catalog: ShippedCatalog = toml::from_str(include_str!("review_risks.toml"))
            .expect("the embedded review risk catalog must be valid TOML");
        catalog.review_risks
    })
}

/// Every check there is, the shipped ones first, with the kind of work it is
/// for unless the settings say otherwise.
pub(crate) fn library(config: &Config) -> impl Iterator<Item = (Option<WorkKind>, RiskCheck)> {
    let shipped = shipped().iter().flat_map(|(kind, checks)| {
        let checks = checks.iter().cloned();
        checks.map(|check| (Some(*kind), check))
    });
    let own = config.own_checks.iter().map(|(id, check)| {
        let check = RiskCheck {
            id: id.clone(),
            problem: check.problem.clone(),
            detect: check.detect.clone(),
            code_review: None,
        };
        (None, check)
    });
    shipped.chain(own)
}

/// The checks that an agent has, which is a kind of work or one of the user's
/// own.
pub(crate) fn effective(config: &Config, agent: &str) -> Vec<RiskCheck> {
    library(config)
        .filter(|(home, check)| is_for(config, agent, *home, &check.id))
        .map(|(_, check)| check)
        .collect()
}

/// Whether an agent has the check `id`, which is for `home` unless the settings
/// say otherwise.
fn is_for(config: &Config, agent: &str, home: Option<WorkKind>, id: &str) -> bool {
    let at_home = home.is_some_and(|home| work_kind_name(home) == agent);
    config.has_check(agent, id, at_home)
}

/// The kinds of work that have the check `id`. The agents of the user count as
/// one kind.
pub(crate) fn kinds_with(config: &Config, home: Option<WorkKind>, id: &str) -> Vec<WorkKind> {
    let shipped = WorkKind::ALL.into_iter();
    let shipped = shipped.filter(|kind| is_for(config, work_kind_name(*kind), home, id));
    let mut own = config.agents.keys();
    let own = own.any(|agent| is_for(config, agent, home, id));
    shipped.chain(own.then_some(WorkKind::Custom)).collect()
}

/// What a code review judges with a check of `kind`.
pub(crate) fn code_review_use(kind: WorkKind, check: &RiskCheck) -> CodeReviewUse {
    let used = check.code_review;
    used.unwrap_or_else(|| CodeReviewUse::of_kind(kind))
}

/// Whether antislop ships a check with this id.
fn is_shipped(id: &str) -> bool {
    let mut checks = shipped().values().flatten();
    checks.any(|check| check.id == id)
}

fn is_risk_id(id: &str) -> bool {
    id.strip_prefix('R').is_some_and(|digits| {
        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
    })
}

fn validate_text(text: &str) -> Result<()> {
    require(!text.trim().is_empty(), "the text must not be blank")?;
    require(
        !text.chars().any(char::is_control),
        "the text must contain no tabs, line breaks or other control characters",
    )
}

/// Render one catalog row using the same template as reviewer prompts.
pub(crate) fn render_check(check: &RiskCheck) -> (String, String) {
    (
        check.id.clone(),
        format!(
            crate::lean::prompts::template!(RISK_CHECK),
            problem = check.problem,
            detect = check.detect
        ),
    )
}

/// The problem a rendered check names, without how to check for it.
pub(crate) fn problem_of(rendered: &str) -> &str {
    let (_, how) = render_check(&RiskCheck {
        id: String::new(),
        problem: String::new(),
        detect: String::new(),
        code_review: None,
    });
    let problem = rendered.split_once(&how);
    problem.map_or(rendered, |(problem, _)| problem)
}

/// Byte accounting for an ordered selection. `encoded_bytes` is the exact
/// compact JSON array encoding used for the retained pin. `rendered_bytes`
/// is the selected obligation lines, including their newline separators;
/// `rendered_prompt_bytes` also includes the newline before the first risk
/// when it follows the mandatory goal/criteria in a reviewer prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SelectionAccounting {
    pub encoded_bytes: usize,
    pub rendered_bytes: usize,
    pub entries: usize,
}

impl Default for SelectionAccounting {
    fn default() -> Self {
        Self {
            encoded_bytes: 2, // the empty JSON array `[]`
            rendered_bytes: 0,
            entries: 0,
        }
    }
}

impl SelectionAccounting {
    pub fn rendered_prompt_bytes(&self) -> usize {
        self.rendered_bytes
            .saturating_add(usize::from(self.entries != 0))
    }

    fn add(&mut self, id: &str, text: &str) -> Result<()> {
        let entry = serde_json::to_vec(&selection_entry(id, text))?;
        let comma = usize::from(self.entries != 0);
        let entry_with_comma = comma
            .checked_add(entry.len())
            .ok_or_else(|| Error::Invalid("review risk selection size overflow".into()))?;
        self.encoded_bytes = if self.entries == 0 {
            2usize
                .checked_add(entry.len())
                .ok_or_else(|| Error::Invalid("review risk selection size overflow".into()))?
        } else {
            self.encoded_bytes
                .checked_add(entry_with_comma)
                .ok_or_else(|| Error::Invalid("review risk selection size overflow".into()))?
        };
        let line = format!(
            crate::lean::prompts::template!(OBLIGATIONS_TEXT),
            id = id,
            text = text
        );
        let line_with_comma = comma
            .checked_add(line.len())
            .ok_or_else(|| Error::Invalid("review risk selection size overflow".into()))?;
        self.rendered_bytes = self
            .rendered_bytes
            .checked_add(line_with_comma)
            .ok_or_else(|| Error::Invalid("review risk selection size overflow".into()))?;
        self.entries += 1;
        Ok(())
    }
}

fn selection_entry(id: &str, text: &str) -> Value {
    serde_json::json!({"id": id, "text": text})
}

/// Encode exactly the same `{id,text}` array shape as the store's pin row.
pub(crate) fn encode_selection<'a>(
    entries: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<String> {
    let values = entries
        .into_iter()
        .map(|(id, text)| selection_entry(id, text))
        .collect::<Vec<_>>();
    Ok(serde_json::to_string(&Value::Array(values))?)
}

/// Measure an already structurally validated selection without applying
/// admission limits. This is used by configuration validation and by the
/// explicit historical transport check.
pub(crate) fn account_selection<'a>(
    entries: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<SelectionAccounting> {
    let mut accounting = SelectionAccounting::default();
    for (id, text) in entries {
        accounting.add(id, text)?;
    }
    Ok(accounting)
}

/// What every selection has to be, also one that was pinned long ago: checks
/// that antislop knows by their ids, each once and with a text.
pub(crate) fn validate_selection_structure<'a>(
    entries: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<()> {
    let mut seen = BTreeSet::new();
    for (index, (id, text)) in entries.into_iter().enumerate() {
        let entry = |problem: &str| {
            Error::Invalid(format!("review risk selection[{index}], {id:?}: {problem}"))
        };
        if !is_risk_id(id) && !is_hygiene_obligation_id(id) {
            return Err(entry("this is no id of a check"));
        }
        validate_text(text).map_err(|error| entry(&error.to_string()))?;
        if !seen.insert(id) {
            return Err(entry("the id repeats"));
        }
    }
    Ok(())
}

/// Validates a new selection, which also has to fit the size limit.
pub(crate) fn validate_admission<'a>(
    entries: impl IntoIterator<Item = (&'a str, &'a str)> + Clone,
) -> Result<()> {
    validate_selection_structure(entries.clone())?;
    validate_selection_budget(&account_selection(entries)?)
}

/// Checks both sizes of a selection that is otherwise valid.
pub(crate) fn validate_selection_budget(accounting: &SelectionAccounting) -> Result<()> {
    let rendered = accounting.rendered_prompt_bytes();
    if accounting.encoded_bytes > MAX_RISK_SELECTION_BYTES || rendered > MAX_RISK_SELECTION_BYTES {
        return Err(Error::Invalid(format!(
            "aggregate review risk selection is too large: encoded={} bytes, rendered prompt={} bytes; each limit is {MAX_RISK_SELECTION_BYTES} bytes (1 MiB)",
            accounting.encoded_bytes, rendered
        )));
    }
    Ok(())
}

/// Refuses own checks that no reviewer could be asked, and more of them than
/// fit one review.
pub(crate) fn validate(config: &Config) -> Result<()> {
    for (id, check) in &config.own_checks {
        validate_own(id, check).map_err(|error| Error::Invalid(format!("check {id}: {error}")))?;
    }
    let shipped = WorkKind::ALL.map(work_kind_name).into_iter();
    for agent in shipped.chain(config.agents.keys().map(String::as_str)) {
        let checks: Vec<_> = effective(config, agent).iter().map(render_check).collect();
        validate_admission(checks.iter().map(|(id, text)| (id.as_str(), text.as_str())))
            .map_err(|error| Error::Invalid(format!("checks of {agent}: {error}")))?;
    }
    Ok(())
}

fn validate_own(id: &str, check: &OwnCheck) -> Result<()> {
    require(
        is_risk_id(id) && id.len() <= MAX_ID_BYTES,
        "its id has to be an R and digits",
    )?;
    require(!is_shipped(id), "antislop ships a check with this id")?;
    for text in [&check.problem, &check.detect] {
        validate_text(text)?;
        require(
            text.len() <= MAX_TEXT_BYTES,
            &format!("a text has at most {MAX_TEXT_BYTES} bytes"),
        )?;
    }
    Ok(())
}
