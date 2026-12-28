//! The risks a reviewer has to rule out. A risk is one check, for which the
//! reviewer must report a status. antislop ships a list per kind of work, and a
//! project can replace it in its configuration; what then holds is the
//! effective catalog.
//!
//! The list a task is first reviewed with is its selection. It is stored with
//! the task (pinned), so that later reviews ask the same. Admission is the check
//! a list has to pass before it may be pinned.
//!
//! Only the immutable TOML shipped with the binary is cached. Project maps
//! are interpreted afresh so two configurations can never share mutable
//! effective state.
//!
//! The validation and rendering helpers in this module are deliberately
//! shared with retained review selections.  In particular, admission limits
//! are not decode limits: an old, structurally valid pin remains readable
//! even when it predates one of the limits below.

use super::{CodeReviewUse, Config, RiskCheck, WorkKind};
use crate::{Error, Result};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

/// New catalog IDs and retained candidate IDs are bounded as ASCII bytes.
/// Historical pins are checked for the same syntax but not this admission
/// limit.
const MAX_RISK_ID_BYTES: usize = 16;
/// Each TOML `problem` and `detect` field is measured in UTF-8 bytes.
const MAX_RISK_FIELD_BYTES: usize = 256;
/// The rendered form is `problem + " How to check: " + detect`.
/// Keep the documented value in sync with `rendered_risk_limit`, which
/// derives the separator from the actual prompt template.
const MAX_RENDERED_RISK_BYTES: usize = 527;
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

/// Raw checks for one kind after applying the whole-list override rule.
pub(crate) fn effective(config: &Config, kind: WorkKind) -> Vec<RiskCheck> {
    if let Some(checks) = config.review_risks.get(&kind) {
        checks.clone()
    } else {
        shipped().get(&kind).cloned().unwrap_or_default()
    }
}

/// What a code review judges with a check of `kind`.
pub(crate) fn code_review_use(kind: WorkKind, check: &RiskCheck) -> CodeReviewUse {
    let rows = shipped().get(&kind).into_iter().flatten();
    let of_shipped = || {
        let mut same = rows.filter(|row| row.id == check.id);
        same.find_map(|row| row.code_review)
    };
    let named = check.code_review.or_else(of_shipped);
    named.unwrap_or_else(|| CodeReviewUse::of_kind(kind))
}

/// The original domain of a shipped ID. This remains known even when a
/// project disables or replaces that domain's list.
fn built_in_kind(id: &str) -> Option<WorkKind> {
    shipped()
        .iter()
        .find_map(|(kind, checks)| checks.iter().any(|check| check.id == id).then_some(*kind))
}

fn entry_path(kind: WorkKind, index: usize) -> String {
    format!(
        "review_risks.{}[{index}]",
        crate::lean::tasks::work_kind_name(kind)
    )
}

fn inherited_entry_path(kind: WorkKind, index: usize) -> String {
    format!(
        "shipped review_risks.{}[{index}] (inherited)",
        crate::lean::tasks::work_kind_name(kind)
    )
}

fn effective_entry_path(config: &Config, kind: WorkKind, index: usize) -> String {
    if config.review_risks.contains_key(&kind) {
        entry_path(kind, index)
    } else {
        inherited_entry_path(kind, index)
    }
}

fn catalog_error(path: &str, reason: &str, repair: &str) -> Error {
    Error::Invalid(format!(
        "invalid review risk catalog at {path}: {reason}; to fix: {repair}"
    ))
}

fn valid_id(id: &str) -> bool {
    id.strip_prefix('R').is_some_and(|digits| {
        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
    })
}

fn reserved_id(id: &str) -> bool {
    id == "goal"
        || id.strip_prefix('C').is_some_and(|digits| {
            !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
        })
}

/// Validate the canonical risk ID syntax. Reserved obligation IDs get a
/// specific diagnostic even though they also fail the R-plus-digits rule.
/// `admission` adds the new per-ID byte limit; historical decoding passes
/// `false` so old pins remain interpretable.
fn validate_id(id: &str, admission: bool) -> Result<()> {
    if reserved_id(id) {
        return Err(Error::Invalid(
            "risk ID is reserved for the goal or an acceptance criterion; choose an R-plus-digits ID"
                .into(),
        ));
    }
    if !valid_id(id) {
        return Err(Error::Invalid(
            "risk IDs must be uppercase R followed by one or more ASCII digits".into(),
        ));
    }
    if admission && id.len() > MAX_RISK_ID_BYTES {
        return Err(Error::Invalid(format!(
            "risk ID is {} ASCII bytes; the new-selection limit is {MAX_RISK_ID_BYTES} bytes",
            id.len()
        )));
    }
    Ok(())
}

fn validate_text_shape(text: &str) -> Result<()> {
    if text.trim().is_empty() {
        return Err(Error::Invalid(
            "risk text must be nonblank; enter visible problem and detection text".into(),
        ));
    }
    if text.chars().any(char::is_control) {
        return Err(Error::Invalid(
            "risk text must contain no control characters; remove tabs, newlines and other controls"
                .into(),
        ));
    }
    Ok(())
}

/// Validate nonblank, control-free rendered risk text and, for new
/// admissions, its rendered byte limit.
fn validate_text(text: &str, admission: bool) -> Result<()> {
    validate_text_shape(text)?;
    if admission && text.len() > rendered_risk_limit() {
        let separator = render_check(&RiskCheck {
            id: String::new(),
            problem: String::new(),
            detect: String::new(),
            code_review: None,
        })
        .1;
        return Err(Error::Invalid(format!(
            "rendered risk text is {} UTF-8 bytes; the limit is {} bytes ({} + {} separator + {})",
            text.len(),
            rendered_risk_limit(),
            MAX_RISK_FIELD_BYTES,
            separator.len(),
            MAX_RISK_FIELD_BYTES
        )));
    }
    Ok(())
}

/// Validate one TOML problem/detect field.
fn validate_field(text: &str) -> Result<()> {
    validate_text_shape(text)?;
    if text.len() > MAX_RISK_FIELD_BYTES {
        return Err(Error::Invalid(format!(
            "risk field is {} UTF-8 bytes; the limit is {MAX_RISK_FIELD_BYTES} bytes",
            text.len()
        )));
    }
    Ok(())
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
    let empty = RiskCheck {
        id: String::new(),
        problem: String::new(),
        detect: String::new(),
        code_review: None,
    };
    let how = render_check(&empty).1;
    let problem = rendered.split_once(&how);
    problem.map_or(rendered, |(problem, _)| problem)
}

/// Derive the maximum rendered row size from the real rendering template,
/// rather than maintaining a second hand-written separator length.
pub(crate) fn rendered_risk_limit() -> usize {
    let empty = RiskCheck {
        id: String::new(),
        problem: String::new(),
        detect: String::new(),
        code_review: None,
    };
    debug_assert_eq!(render_check(&empty).1, " How to check: ");
    let limit = 2 * MAX_RISK_FIELD_BYTES + render_check(&empty).1.len();
    debug_assert_eq!(limit, MAX_RENDERED_RISK_BYTES);
    limit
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

fn selection_error(index: usize, field: &str, error: Error) -> Error {
    Error::Invalid(format!(
        "review risk selection[{index}].{field}: {error}; repair that entry"
    ))
}

/// Structural validation shared by new candidates and historical decode.
/// It deliberately has no ID/text/aggregate size checks.
pub(crate) fn validate_selection_structure<'a>(
    entries: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<()> {
    let mut seen = BTreeSet::new();
    for (index, (id, text)) in entries.into_iter().enumerate() {
        validate_id(id, false).map_err(|error| selection_error(index, "id", error))?;
        validate_text(text, false).map_err(|error| selection_error(index, "text", error))?;
        if !seen.insert(id) {
            return Err(selection_error(
                index,
                "id",
                Error::Invalid(format!("repeats id {id}; remove or rename the duplicate")),
            ));
        }
    }
    Ok(())
}

/// Validate a new candidate, including per-entry and aggregate admission
/// limits. The returned accounting describes the actual encoded and
/// rendered representations used by the runtime.
pub(crate) fn validate_admission<'a>(
    entries: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<SelectionAccounting> {
    let mut seen = BTreeSet::new();
    let mut accounting = SelectionAccounting::default();
    for (index, (id, text)) in entries.into_iter().enumerate() {
        validate_id(id, true).map_err(|error| selection_error(index, "id", error))?;
        validate_text(text, true).map_err(|error| selection_error(index, "text", error))?;
        if !seen.insert(id) {
            return Err(selection_error(
                index,
                "id",
                Error::Invalid(format!("repeats id {id}; remove or rename the duplicate")),
            ));
        }
        accounting.add(id, text)?;
        validate_selection_budget(&accounting).map_err(|error| {
            Error::Invalid(format!(
                "{error}; reduce the selection or shorten its text so both representations fit"
            ))
        })?;
    }
    Ok(accounting)
}

/// Check the aggregate encoded/rendered budget after all entries have been
/// structurally validated. Configuration callers add their TOML path to the
/// error; store callers get the same limit and repair guidance directly.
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

/// Validate one row for a newly rendered effective selection. This is the
/// non-TOML-path counterpart used by independent review callers that may
/// hold a directly constructed `Config` rather than a loaded one.
pub(crate) fn validate_check_admission(check: &RiskCheck) -> Result<()> {
    validate_id(&check.id, true)?;
    validate_field(&check.problem)?;
    validate_field(&check.detect)?;
    validate_text(&render_check(check).1, true)?;
    Ok(())
}

fn validate_check(check: &RiskCheck, path: &str) -> Result<()> {
    validate_id(&check.id, true).map_err(|error| {
        catalog_error(
            &format!("{path}.id"),
            &error.to_string(),
            "replace the ID with an uppercase R followed by at most 15 ASCII digits",
        )
    })?;
    for (field, value) in [("problem", &check.problem), ("detect", &check.detect)] {
        validate_field(value).map_err(|error| {
            catalog_error(
                &format!("{path}.{field}"),
                &error.to_string(),
                &format!("enter a nonblank, control-free {field} of at most 256 UTF-8 bytes"),
            )
        })?;
    }
    let rendered = render_check(check).1;
    validate_text(&rendered, true).map_err(|error| {
        catalog_error(
            path,
            &format!("rendered entry is invalid: {error}"),
            "shorten problem/detect so the complete rendered entry is at most 527 UTF-8 bytes",
        )
    })?;
    Ok(())
}

/// Validate the effective catalog, including inherited rows. Built-in IDs
/// have a permanent owning domain: disabling that domain does not make its
/// IDs available for reassignment elsewhere.
pub(crate) fn validate(config: &Config) -> Result<()> {
    let mut locations: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut selections: BTreeMap<WorkKind, Vec<(String, String)>> = BTreeMap::new();
    for kind in WorkKind::ALL {
        let checks = effective(config, kind);
        let mut rendered = Vec::with_capacity(checks.len());
        for (index, check) in checks.iter().enumerate() {
            let check_path = effective_entry_path(config, kind, index);
            validate_check(check, &check_path)?;
            let location = if config.review_risks.contains_key(&kind) {
                format!("{check_path}.id")
            } else {
                format!("{}.id (inherited shipped default)", entry_path(kind, index))
            };
            locations
                .entry(check.id.clone())
                .or_default()
                .push(location);
            if let Some(original) = built_in_kind(&check.id)
                && original != kind
            {
                let duplicate = locations
                    .get(&check.id)
                    .filter(|paths| paths.len() > 1)
                    .map(|paths| format!("; duplicate locations: {}", paths.join(" and ")))
                    .unwrap_or_default();
                return Err(catalog_error(
                    &check_path,
                    &format!(
                        "built-in risk ID {id} belongs to {original_domain}; it cannot be reassigned{duplicate}",
                        id = check.id,
                        original_domain = crate::lean::tasks::work_kind_name(original)
                    ),
                    "keep the built-in ID in its original domain or choose a new risk ID",
                ));
            }
            rendered.push(render_check(check));
        }
        selections.insert(kind, rendered);
    }
    for (id, paths) in &locations {
        if paths.len() > 1 {
            return Err(catalog_error(
                &format!("review risk ID {id}"),
                &format!("duplicate effective risk ID at {}", paths.join(" and ")),
                "remove or rename one of the duplicate entries so every effective ID is unique",
            ));
        }
    }
    // Validate every effective kind, including an explicitly empty list and
    // inherited shipped rows. The light task subset is a filtered view of
    // this same bounded selection, not a separate unbounded catalog.
    for (kind, selection) in selections {
        validate_admission(
            selection
                .iter()
                .map(|(id, text)| (id.as_str(), text.as_str())),
        )
        .map_err(|error| {
            let path = if config.review_risks.contains_key(&kind) {
                format!("review_risks.{}", crate::lean::tasks::work_kind_name(kind))
            } else {
                format!(
                    "shipped review_risks.{} (inherited)",
                    crate::lean::tasks::work_kind_name(kind)
                )
            };
            catalog_error(
                &path,
                &error.to_string(),
                "reduce the number of entries or shorten problem/detect text",
            )
        })?;
    }
    Ok(())
}
