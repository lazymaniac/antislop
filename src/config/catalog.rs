//! The compiled-in catalog of curated model ids per provider.
//!
//! Refresh note: the ids below were verified against the installed CLIs on
//! the planning date via the exact `list_args` commands (`agy models`,
//! `opencode models`, `gemini --list-models`, `pi --list-models`) and, for
//! codex/claude — which offer no confirmed non-interactive listing — the
//! model catalog embedded in the installed CLIs (codex 0.180.0;
//! claude 2.1.358) / official docs. Re-probe those commands and this table
//! when models rotate, and bump [`CATALOG_VERSION`] on refresh.

use super::ProviderKind;

/// Bumped whenever the curated catalog content is refreshed. A refresh that
/// drops the version would break this compile-time pin.
const _: () = assert!(crate::config::catalog::CATALOG_VERSION >= 2);

/// Bumped whenever the curated catalog content is refreshed.
pub(crate) const CATALOG_VERSION: u32 = 2;

/// The curated model ids for `provider`, latest first.
///
/// The `match` covers every [`ProviderKind`] variant, so a seventh provider
/// kind fails to compile until its catalog entry exists. Entries are never
/// empty (the config tests pin per-kind completeness); discovery falls back
/// to this table whenever a live listing fails or parses empty.
pub(crate) fn catalog_models(provider: &ProviderKind) -> &'static [&'static str] {
    match provider {
        ProviderKind::Claude => &[
            "fable",
            "claude-fable-5-2",
            "opus",
            "claude-opus-5-6",
            "sonnet",
            "claude-sonnet-5-6",
            "haiku",
            "claude-haiku-5-5",
        ],
        ProviderKind::Codex => &[
            "gpt-6.3-astra",
            "gpt-6.2-astra",
            "gpt-6.2-sol",
            "gpt-6.1-terra",
            "gpt-6.1-sol",
            "gpt-6-astra",
            "gpt-6-sol",
            "gpt-6-luna",
            "gpt-5.6-luna",
        ],
        ProviderKind::Gemini => &[
            "gemini-3.5-flash",
            "gemini-3.1-flash-lite",
            "gemini-2.5-pro",
            "auto",
        ],
        ProviderKind::Agy => &[
            "gemini-4-neon-xhigh",
            "gemini-4-neon-high",
            "gemini-4-neon-medium",
            "gemini-4-neon-low",
            "gemini-4-carbon-high",
            "gemini-4-carbon-medium",
            "gemini-4-carbon-low",
            "gemini-helium-xhigh",
            "gemini-helium-high",
            "gemini-helium-medium",
            "gemini-helium-low",
            "gemini-4-hydrogen-xhigh",
            "gemini-4-hydrogen-high",
            "gemini-4-hydrogen-medium",
            "gemini-4-hydrogen-low",
            "gemini-pro-orchestrator-neon",
            "gemini-pro-orchestrator",
            "claude-opus-5-5-high",
            "claude-opus-5-5-medium",
            "claude-opus-5-5-low",
            "claude-sonnet-5-5-high",
            "claude-sonnet-5-5-medium",
            "claude-sonnet-5-5-low",
        ],
        ProviderKind::Opencode => &[
            "opencode/big-pickle",
            "opencode/deepseek-v4.1-flash-free",
            "opencode/flint-v1.1-free",
            "opencode/hy4-flash-free",
            "opencode/iceman-free",
            "opencode/mimo-v2.6-flash-free",
            "opencode/muse-ember-1.1-free",
            "opencode/nemotron-3.5-lightning-free",
            "opencode/nemotron-3.5-super-vl-free",
            "opencode/subq-savant-1.4-free",
            "colibri/glm-5.3",
        ],
        ProviderKind::Pi => &["omlx/NemoChonk-Nano-95B-A7B-Preview-oQ4e-mtp"],
    }
}
