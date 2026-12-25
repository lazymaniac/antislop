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
    Rule(Login, &["{error_mark} Not logged in · Please run /login"]),
    Rule(Login, &["{error_mark} Login expired · Please run /login"]),
    Rule(
        Login,
        &["{error_mark} OAuth token revoked · Please run /login"],
    ),
    Rule(
        Login,
        &[
            "{error_mark} Please run /login · API Error: 401 OAuth access token has expired.< Obtain a new token or refresh your existing token.>",
        ],
    ),
    Rule(
        Login,
        &["{error_mark} Please run /login · API Error: 401 Invalid authentication credentials"],
    ),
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
    Rule(
        Unavailable,
        &["{error_mark} API Error: Unable to connect to API. Check your internet connection"],
    ),
    Rule(
        Unavailable,
        &["{error_mark} API Error: Unable to connect to API ({code})"],
    ),
    Rule(
        Unavailable,
        &[
            "{error_mark} API Error: Connection refused — a firewall or proxy may be blocking it ({code})",
        ],
    ),
    Rule(
        Unavailable,
        &[
            "{error_mark} API Error: Can't reach the API server — check your internet or DNS ({code})",
        ],
    ),
    Rule(
        Unavailable,
        &["{error_mark} API Error: No internet route — check your connection or VPN ({code})"],
    ),
    Rule(
        Unavailable,
        &[
            "{error_mark} API Error: Couldn't connect through your proxy ({code}) — the proxy refused the tunnel: check its credentials and that it allows this host",
        ],
    ),
    Rule(
        Unavailable,
        &["{error_mark} API Error: Connection dropped ({code})"],
    ),
    Rule(
        Unavailable,
        &[
            "{error_mark} API Error: Request timed out<. Check your internet connection and proxy settings>",
        ],
    ),
    Rule(
        Unavailable,
        &[
            "{error_mark} API Error: No response from API (waited {wait}<, then {wait} on the retry>). If a proxy or gateway on your network holds responses until they complete, raise API_TIMEOUT_MS or CLAUDE_STREAM_FIRST_BYTE_TIMEOUT_MS to wait longer.",
        ],
    ),
    Rule(
        Unavailable,
        &[
            "{error_mark} API Error: Request rejected (429) · this may be a temporary capacity issue. If it persists, check {status_page}.",
        ],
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
    Rule(
        Unavailable,
        &["■ stream disconnected before completion: stream closed before response.completed"],
    ),
    Rule(
        Unavailable,
        &["■ stream disconnected before completion: idle timeout waiting for SSE"],
    ),
    Rule(
        Unavailable,
        &["■ stream disconnected before completion: idle timeout waiting for websocket"],
    ),
    Rule(
        Unavailable,
        &[
            "■ stream disconnected before completion: Transport error: network error: error decoding response body",
        ],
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
