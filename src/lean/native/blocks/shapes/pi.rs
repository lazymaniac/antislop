//! The adapter errors of Pi, which has no screen to read.

use super::BlockCause::{Login, Quota, Unavailable};
use super::Rule;

pub(in crate::lean::native::blocks) const PI: &[Rule] = &[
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

pub(in crate::lean::native::blocks) const PI_LOCAL_MEMORY: &[Rule] = &[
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
