use super::BlockCause::{self, Login, Quota, Unavailable};
use crate::config::ProviderKind;

pub(super) fn rules_for(provider: ProviderKind) -> &'static [Rule] {
    match provider {
        ProviderKind::Claude => CLAUDE,
        ProviderKind::Codex => CODEX,
        ProviderKind::Agy => AGY,
        ProviderKind::Gemini => GEMINI,
        ProviderKind::Opencode => OPENCODE,
        ProviderKind::Pi => &[],
    }
}

pub(super) struct Rule(pub(super) BlockCause, pub(super) &'static [&'static str]);

const CLAUDE: &[Rule] = &[
    Rule(
        Quota,
        &[
            "⎿ You've hit your {optional_window_name}limit< · resets {possibly_dated_time}>< ({zone})>",
        ],
    ),
    Rule(
        Quota,
        &["∷ Usage limit reached< again> · set to continue automatically at {clock}"],
    ),
    Rule(
        Quota,
        &["⚠ Usage limit reached · limit resets {clock}< · /upgrade for higher limits>"],
    ),
    Rule(Login, &["⎿ Not logged in · Please run /login"]),
    Rule(Login, &["⎿ Login expired · Please run /login"]),
    Rule(Login, &["⎿ OAuth token revoked · Please run /login"]),
    Rule(Login, &["⎿ Invalid API key · Fix external API key"]),
    Rule(
        Login,
        &[
            "Select login method:",
            "<❯ >1. Claude account with subscription<{text}>",
        ],
    ),
    Rule(
        Unavailable,
        &[
            "{error_mark} API Error: Repeated 529 Overloaded errors. The API is at capacity — this is usually temporary. Try again in a moment. If it persists, check {status_page}.",
        ],
    ),
    Rule(
        Unavailable,
        &[
            "{error_mark} API Error: 529 Overloaded. This is a server-side issue, usually temporary — try again in a moment. If it persists, check {status_page}.",
        ],
    ),
    Rule(
        Unavailable,
        &[
            "{error_mark} API Error: 500 Internal server error. This is a server-side issue, usually temporary — try again in a moment. If it persists, check {status_page}.",
        ],
    ),
    Rule(
        Unavailable,
        &["{error_mark} API Error: Server is temporarily limiting requests (not your usage limit)"],
    ),
];

const CODEX: &[Rule] = &[
    Rule(
        Quota,
        &["■ You've hit your usage limit.< Try again at {possibly_dated_time}.>"],
    ),
    Rule(Quota, &["■ You've hit your usage limit. Try again later."]),
    Rule(
        Quota,
        &[
            "■ You've hit your usage limit for {name}. Switch to another model now, or {retry_advice}",
        ],
    ),
    Rule(
        Quota,
        &["■ You've hit your usage limit. Upgrade to {text} {retry_advice}"],
    ),
    Rule(
        Quota,
        &["■ You've hit your usage limit. Visit {text} {retry_advice}"],
    ),
    Rule(
        Quota,
        &["■ You've hit your usage limit. To get more access now, {text} {retry_advice}"],
    ),
    Rule(
        Login,
        &["■ Your access token could not be refreshed. Please log out and sign in again."],
    ),
    Rule(
        Login,
        &[
            "■ Your access token could not be refreshed because you have since logged out or signed in to another account. Please sign in again.",
        ],
    ),
    Rule(
        Login,
        &[
            "Sign in with ChatGPT to use Codex as part of your paid plan",
            "or connect an API key for usage-based billing",
        ],
    ),
    Rule(
        Unavailable,
        &["■ Selected model is at capacity. Please try a different model."],
    ),
    Rule(
        Unavailable,
        &["■ exceeded retry limit, last status: 429 Too Many Requests<, request id: {name}>"],
    ),
    Rule(
        Unavailable,
        &["■ exceeded retry limit, last status: 503 Service Unavailable<, request id: {name}>"],
    ),
    Rule(
        Unavailable,
        &[
            "■ unexpected status 503 Service Unavailable: {text}, url: {name}<, cf-ray: {name}><, request id: {name}>",
        ],
    ),
    Rule(
        Unavailable,
        &["■ We're currently experiencing high demand, which may cause temporary errors."],
    ),
];

const AGY: &[Rule] = &[
    Rule(
        Quota,
        &["You've reached your quota limit.< Resets {possibly_dated_time}.>"],
    ),
    Rule(
        Login,
        &["Welcome to the Antigravity CLI. You are currently not signed in."],
    ),
    Rule(Login, &["Welcome back! You are currently not signed in."]),
    Rule(
        Unavailable,
        &["Our servers are experiencing high traffic right now, please try again in a minute."],
    ),
];

const GEMINI: &[Rule] = &[
    Rule(
        Quota,
        &[
            "Usage limit reached for {gemini_model}.",
            "/model to switch models.",
        ],
    ),
    Rule(
        Login,
        &[
            "Terms of Services and Privacy Notice for Gemini CLI",
            "(Use Enter to select)",
        ],
    ),
    Rule(
        Unavailable,
        &[
            "We are currently experiencing high demand< for {gemini_model}>.",
            "/model to switch models.",
        ],
    ),
];

const OPENCODE: &[Rule] = &[
    Rule(
        Quota,
        &[
            "<{spinner} >Free usage exceeded, subscribe to Go [retrying <in {wait} >attempt #{num}]< esc interrupt>",
        ],
    ),
    Rule(
        Unavailable,
        &[
            "<{spinner} >Provider is overloaded [retrying <in {wait} >attempt #{num}]< esc interrupt>",
        ],
    ),
];

pub(super) const PI: &[Rule] = &[
    Rule(
        Quota,
        &["You have hit your ChatGPT usage limit< ({name} plan)>.< Try again in ~{num} min.>"],
    ),
    Rule(Login, &["No API key for provider: {name}"]),
    Rule(
        Unavailable,
        &["Connection error.: connect ECONNREFUSED {name}"],
    ),
    Rule(
        Unavailable,
        &["terminated: other side closed (UND_ERR_SOCKET)"],
    ),
    Rule(
        Unavailable,
        &[
            "Model '{name}' is busy; cannot start work while unload is pending until active requests finish or are aborted",
        ],
    ),
    Rule(
        Unavailable,
        &["Request aborted because model '{name}' is being unloaded"],
    ),
];

pub(super) const PI_LOCAL_MEMORY: &[Rule] = &[
    Rule(
        Unavailable,
        &[
            "[METAL] Command buffer execution failed: Insufficient Memory (00000008:kIOGPUCommandBufferCallbackErrorOutOfMemory).",
        ],
    ),
    Rule(
        Unavailable,
        &[
            "oMLX prefill memory guard rejected this prompt: Prefill would require ~{num} GB peak {text}",
        ],
    ),
    Rule(
        Unavailable,
        &["oMLX memory guard: Request aborted mid-prefill: process memory limit exceeded {text}"],
    ),
];
