use super::*;
use crate::lean::native::SCREEN_LINES;
use std::{
    fs, mem,
    path::{Path, PathBuf},
};

const PROVIDERS: [(ProviderKind, &str, &str); 6] = [
    (ProviderKind::Claude, "claude", "Claude"),
    (ProviderKind::Codex, "codex", "Codex"),
    (ProviderKind::Agy, "agy", "Agy"),
    (ProviderKind::Gemini, "gemini", "Gemini"),
    (ProviderKind::Opencode, "opencode", "OpenCode"),
    (ProviderKind::Pi, "pi", "Pi"),
];
const MARKS: [&str; 3] = ["real", "documented", "synthetic"];
const ROOT: &str = "tests/fixtures/provider_blocks";

struct Sample {
    provider: ProviderKind,
    path: String,
    cause: Option<BlockCause>,
    text: String,
}

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_owned()
}

fn samples() -> Vec<Sample> {
    let mut samples = Vec::new();
    for (provider, directory, _) in PROVIDERS {
        let directory = format!("{ROOT}/{directory}");
        for entry in fs::read_dir(repository().join(&directory)).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            let mut parts = name.splitn(3, '-');
            let cause = parts.next().unwrap();
            let mark = parts.next().unwrap();
            assert!(MARKS.contains(&mark), "{name} states no sample source");
            let path = format!("{directory}/{name}");
            samples.push(Sample {
                provider,
                cause: (cause != "none").then(|| BlockCause::parse(cause).expect(&path)),
                text: fs::read_to_string(repository().join(&path)).unwrap(),
                path,
            });
        }
    }
    samples
}

fn classify(provider: ProviderKind, text: &str) -> Option<ProviderBlock> {
    if provider == ProviderKind::Pi {
        classify_pi(text)
    } else {
        classify_screen(provider, text)
    }
}

pub(super) fn cause(provider: ProviderKind, text: &str) -> Option<BlockCause> {
    classify(provider, text).map(|block| block.cause)
}

#[track_caller]
pub(super) fn assert_unrecognized(texts: &[&str]) {
    for text in texts {
        for (provider, name, _) in PROVIDERS {
            assert_eq!(classify(provider, text), None, "{name}: {text}");
            assert_eq!(classify_screen(provider, text), None, "{name}: {text}");
        }
    }
}

#[test]
fn every_sample_classifies_to_the_cause_in_its_name() {
    let samples = samples();
    for sample in &samples {
        assert_eq!(
            cause(sample.provider, &sample.text),
            sample.cause,
            "{}",
            sample.path
        );
        assert!(!sample.text.contains("/Users/"), "{}", sample.path);
        assert!(!sample.text.contains("/home/"), "{}", sample.path);
    }
    for (provider, name, _) in PROVIDERS {
        assert!(
            samples
                .iter()
                .any(|sample| sample.provider == provider && sample.cause.is_some()),
            "{name} has no sample"
        );
    }
}

#[test]
fn a_block_carries_the_redacted_message_of_the_newest_match() {
    let screen =
        include_str!("../../../../tests/fixtures/provider_blocks/claude/quota-real-screen.txt");
    let block = classify_screen(ProviderKind::Claude, screen).unwrap();
    assert_eq!(
        block.reason,
        "⎿  You've hit your 5-hour limit · resets 2:30am (Europe/Warsaw)"
    );
    assert_eq!(block.resets_at_ms, None);

    let later = format!("{screen}\n  ⎿  You've hit your 5-hour limit · resets 9:20am\n");
    let block = classify_screen(ProviderKind::Claude, &later).unwrap();
    assert_eq!(
        block.reason,
        "⎿  You've hit your 5-hour limit · resets 9:20am"
    );

    let wrapped =
        include_str!("../../../../tests/fixtures/provider_blocks/codex/quota-documented-plus.txt");
    let block = classify_screen(ProviderKind::Codex, wrapped).unwrap();
    assert!(block.reason.ends_with("or try again at 3:45 PM."));
    assert!(block.reason.contains("[REDACTED]"));
    assert!(!block.reason.contains("https://"));
}

#[test]
fn a_cause_name_parses_back() {
    for name in [
        "quota",
        "login",
        "cli_missing",
        "start_failed",
        "unavailable",
    ] {
        assert_eq!(BlockCause::parse(name).map(BlockCause::name), Some(name));
    }
    assert_eq!(BlockCause::parse("provider_limit"), None);
}

#[test]
fn quoted_or_prefixed_limit_text_is_not_a_block() {
    assert_unrecognized(&[
        "error: quota exceeded and",
        "Error: quota exceeded",
        " For resumed live startup status before boundary with line\n error: quota exceeded and",
        "You've hit your 5-hour limit · resets 2:30am (Europe/Warsaw)",
        "`⎿  You've hit your 5-hour limit · resets 2:30am`",
        "> ⎿  You've hit your 5-hour limit · resets 2:30am",
        "  12 +  ⎿  You've hit your 5-hour limit · resets 2:30am",
        "The error was: You've hit your 5-hour limit · resets 2:30am",
        "  ⎿  You've hit your 5-hour limit · resets 2:30am, as the log said",
        "  ⎿  \"You've hit your 5-hour limit · resets 2:30am\"",
        "⏺ Usage limit reached · set to continue automatically at 2:30am",
        "Usage limit reached · limit resets 2:30am",
        "• You've hit your usage limit. Try again later.",
        "You've hit your usage limit. Try again later.",
        "> You've reached your quota limit.",
        "✦ We are currently experiencing high demand.",
        "The CLI said Connection error.: connect ECONNREFUSED 127.0.0.1:8000",
        "Error: terminated: other side closed (UND_ERR_SOCKET)",
        "error: No API key for provider: anthropic in the config",
    ]);
}

#[test]
fn tool_output_saying_not_logged_in_is_not_a_login_block() {
    assert_unrecognized(&[
        "  ⎿  Not logged in",
        "  ⎿  Not logged in. Run gh auth login to authenticate.",
        "  ⎿  Error: Not logged in",
        "  ⎿  error: not logged in · please run /login",
        "⏺ Bash(npm whoami)\n  ⎿  Not logged in\n     Please run npm login",
        "Not logged in",
        "Not logged in · Please run /login",
        "  ⎿  Authentication required",
        "  ⎿  Select login method:",
    ]);
}

#[test]
fn agent_text_and_code_about_quota_or_login_are_not_blocks() {
    assert_unrecognized(&[
        "⏺ The quota is exceeded when a user is not logged in, so I added a login check.",
        "• Rate limit and usage limit handling now lives in quota.rs.",
        "✦ Please sign in to continue is the message the login page shows.",
        "  if error.contains(\"quota\") || error.contains(\"Not logged in\") {",
        "      line.starts_with(\"you've hit your usage limit\")",
        "  return Err(\"429 Too Many Requests\");",
        "Select login method:",
        "How would you like to authenticate for this project?",
        "Terms of Services and Privacy Notice for Gemini CLI",
        "Usage limit reached for gemini-2.5-pro.",
        "We are currently experiencing high demand.",
        "Sign in with ChatGPT to use Codex as part of your paid plan",
    ]);
}

#[test]
fn task_results_are_not_blocks() {
    assert_unrecognized(&[
        "[review_rejected] The login form ignores the quota.",
        "result rejected: the task failed",
    ]);
}

#[test]
fn the_text_of_a_missing_cli_launch_error_is_not_a_block() {
    assert_unrecognized(&["No such file or directory (os error 2)"]);
}

#[test]
fn cancellations_and_daemon_stops_are_not_blocks() {
    assert_unrecognized(&[
        "agent turn cancelled",
        "[cancelled] the agent session was stopped",
        "⎿  Interrupted · What should Claude do instead?",
    ]);
}

#[test]
fn the_gateway_sign_in_is_not_a_provider_login() {
    assert_unrecognized(&["antislop: needs sign-in", "Pi MCP transport: needs sign-in"]);
}

#[test]
fn approval_dialogs_are_not_blocks() {
    let mut read = 0;
    for (provider, directory, _) in PROVIDERS {
        let directory = repository()
            .join("tests/fixtures/approvals")
            .join(directory);
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            let recorded_sign_in = path.ends_with("gemini/auth_live.txt");
            if recorded_sign_in {
                assert_eq!(
                    cause(provider, &fs::read_to_string(&path).unwrap()),
                    Some(BlockCause::Login)
                );
                continue;
            }
            read += 1;
            let screen = fs::read_to_string(&path).unwrap();
            assert_eq!(classify_screen(provider, &screen), None, "{path:?}");
        }
    }
    assert!(read > 20);
}

#[test]
fn the_screen_tail_of_a_gemini_sign_in_box_is_a_login_block() {
    let screen = include_str!("../../../../tests/fixtures/approvals/gemini/auth_live.txt");
    let lines: Vec<&str> = screen.lines().collect();
    let tail = lines[lines.len() - SCREEN_LINES..].join("\n");
    assert_eq!(cause(ProviderKind::Gemini, &tail), Some(BlockCause::Login));
}

#[test]
fn a_gemini_dialog_names_one_model_or_all_pro_models() {
    for (title, expected) in [
        ("Usage limit reached", BlockCause::Quota),
        (
            "We are currently experiencing high demand",
            BlockCause::Unavailable,
        ),
    ] {
        let dialog =
            |model: &str| format!("│ {title} for {model}. │\n│ /model to switch models. │");
        for model in ["all Pro models", "gemini-2.5-flash"] {
            assert_eq!(
                cause(ProviderKind::Gemini, &dialog(model)),
                Some(expected),
                "{model}"
            );
        }
        assert_eq!(cause(ProviderKind::Gemini, &dialog("all the models")), None);
    }
}

const DEMAND: &str =
    "■ We’re currently experiencing high demand, which may cause temporary errors.";

#[test]
fn a_claude_api_error_has_either_mark_and_either_ending() {
    for failure in [
        "Repeated 529 Overloaded errors. The API is at capacity — this is usually temporary. Try again in a moment.",
        "529 Overloaded. This is a server-side issue, usually temporary — try again in a moment.",
        "500 Internal server error. This is a server-side issue, usually temporary — try again in a moment.",
    ] {
        for mark in ["⎿ ", "∷"] {
            for place in [
                "https://status.claude.com",
                "your inference gateway (127.0.0.1:8080)",
                "your inference gateway (gateway.example.com)",
            ] {
                let message = format!("{mark} API Error: {failure} If it persists, check {place}.");
                assert_eq!(
                    cause(ProviderKind::Claude, &message),
                    Some(BlockCause::Unavailable),
                    "{message}"
                );
            }
        }
    }
}

#[test]
fn quoted_or_continued_overload_errors_are_not_blocks() {
    let error = "API Error: 500 Internal server error. This is a server-side issue, usually temporary — try again in a moment. If it persists, check your inference gateway (127.0.0.1:8080).";
    assert_unrecognized(&[
        error,
        &format!("⏺ {error}"),
        &format!("∷ \"{error}\""),
        &format!("∷ `{error}`"),
        &format!("∷ The gateway answered {error}"),
        &format!("∷ {error} That is what the old client printed."),
        "∷ API Error: 529 Overloaded.",
        "∷ API Error: 529 Overloaded. This is a server-side issue, usually temporary — try again in a moment. If it persists, check your inference gateway ().",
        "■ unexpected status 503 Service Unavailable: busy, url: http://127.0.0.1/v1 is what the log said",
        "■ unexpected status 503 Service Unavailable: busy",
        "■ unexpected status 500 Internal Server Error: busy, url: http://127.0.0.1/v1",
        "• We’re currently experiencing high demand, which may cause temporary errors.",
        &format!("{DEMAND} So the client backs off."),
    ]);
}

#[test]
fn only_a_marked_codex_disconnection_with_a_named_reason_is_a_block() {
    let lost = "stream disconnected before completion: stream closed before response.completed";
    assert_eq!(
        cause(ProviderKind::Codex, &format!("■ {lost}")),
        Some(BlockCause::Unavailable)
    );
    assert_unrecognized(&[
        lost,
        &format!("• {lost}"),
        &format!("> ■ {lost}"),
        &format!("■ \"{lost}\""),
        &format!("■ `{lost}`"),
        &format!("■ The log said {lost}"),
        &format!("■ {lost} is what the log said"),
        "■ stream disconnected before completion: Incomplete response returned, reason: content_filter",
        "■ stream disconnected before completion: idle timeout waiting for approval",
        "■ stream disconnected before completion: Transport error: network error: invalid URL",
    ]);
}

#[test]
fn a_codex_error_is_joined_across_the_unindented_lines_it_wraps_onto() {
    let narrow = "■ unexpected status 503 Service Unavailable: The server is busy, please come\n\
                  back later., url: http://127.0.0.1:19604/v1/responses, cf-ray:\n\
                  8f1e2d3c4b5a6978-WAW, request id: req_0123456789abcdef0123456789abcdef";
    let framed = format!("{narrow}\n────────\n› Ask Codex to do anything");
    for screen in [narrow, &framed] {
        let block = classify_screen(ProviderKind::Codex, screen).unwrap();
        assert_eq!(block.cause, BlockCause::Unavailable);
        assert!(
            block.reason.contains("request id: req_"),
            "{}",
            block.reason
        );
        assert!(!block.reason.contains('─'), "{}", block.reason);
    }
    assert_eq!(cause(ProviderKind::Claude, narrow), None);
    let indented_only = "∷ API Error: 529 Overloaded. This is a server-side issue, usually temporary — try again in a moment. If it\n\
                         persists, check https://status.claude.com.";
    assert_eq!(cause(ProviderKind::Claude, indented_only), None);
}

#[test]
fn pi_is_never_classified_from_its_screen() {
    for sample in samples() {
        assert_eq!(classify_screen(ProviderKind::Pi, &sample.text), None);
    }
}

pub(super) fn january_2026_local_ms(day: i32, hour: i32, minute: i32) -> i64 {
    // SAFETY: an all-zero tm is a valid value; mktime reads the fields set here.
    let mut calendar: libc::tm = unsafe { mem::zeroed() };
    calendar.tm_year = 126;
    calendar.tm_mday = day;
    calendar.tm_hour = hour;
    calendar.tm_min = minute;
    calendar.tm_isdst = -1;
    // SAFETY: the structure is initialized.
    unsafe { libc::mktime(&mut calendar) as i64 * 1000 }
}

pub(super) const ZONE: Option<&str> = Some("Europe/Warsaw");

fn limit(reset: &str) -> String {
    format!("⎿  You've hit your 5-hour limit · resets {reset}")
}

#[test]
fn a_reset_later_today_is_today_and_one_past_midnight_is_tomorrow() {
    for (reset, hour, minute) in [
        ("2:10am", 2, 10),
        ("2:30am", 2, 30),
        ("8:30pm", 20, 30),
        ("2:50pm", 14, 50),
        ("9:20am", 9, 20),
        ("10:20am", 10, 20),
        ("12am", 0, 0),
        ("12:05pm", 12, 5),
    ] {
        let at = january_2026_local_ms(15, hour, minute);
        let now = at - 3 * 3_600_000;
        assert_eq!(reset_in_zone(&limit(reset), now, ZONE), Some(at), "{reset}");
    }
    assert_eq!(
        reset_in_zone(&limit("2:30am"), january_2026_local_ms(14, 23, 0), ZONE),
        Some(january_2026_local_ms(15, 2, 30))
    );
}

#[test]
fn a_reset_without_a_zone_or_in_the_local_zone_is_read() {
    let now = january_2026_local_ms(15, 1, 0);
    let expected = Some(january_2026_local_ms(15, 2, 30));
    for message in [
        "⎿  You've hit your 5-hour limit · resets 2:30am",
        "⎿  You've hit your 5-hour limit · resets 2:30am (Europe/Warsaw)",
        "∷ Usage limit reached · set to continue automatically at 2:30am",
        "⚠ Usage limit reached · limit resets 2:30am",
        "⚠ Usage limit reached · limit resets 2:30am · /upgrade for higher limits",
        "■ You’ve hit your usage limit. Upgrade to Plus, or try again at 2:30 AM.",
    ] {
        assert_eq!(reset_in_zone(message, now, ZONE), expected, "{message}");
    }
    assert_eq!(reset_at_ms(&limit("2:30am"), now), expected);
    if let Some(zone) = machine_iana_zone() {
        assert_eq!(
            reset_at_ms(&limit(&format!("2:30am ({zone})")), now),
            expected
        );
    }
    let block = classify_screen(ProviderKind::Claude, &limit("2:30am")).unwrap();
    assert_eq!(block.with_reset_as_of(now).resets_at_ms, expected);
}

#[test]
fn a_foreign_zone_or_an_unparsed_reset_gives_no_time() {
    let now = january_2026_local_ms(15, 1, 0);
    assert_eq!(
        reset_in_zone(&limit("2:30am (America/New_York)"), now, ZONE),
        None
    );
    assert_eq!(
        reset_in_zone(&limit("2:30am (Europe/Warsaw)"), now, None),
        None
    );
    for reset in [
        "soon",
        "Mon 12:00am",
        "Oct 12, 9am",
        "Jan 3rd 3:45 PM.",
        "14:30",
        "13pm",
        "2:75am",
        "2:5am",
        "3:45 PM CET.",
        "2:30am (Europe/Warsaw",
        "2:30am tomorrow",
    ] {
        assert_eq!(reset_in_zone(&limit(reset), now, ZONE), None, "{reset}");
    }
    assert_eq!(reset_in_zone("Try again in ~180 min.", now, ZONE), None);
}

#[test]
fn a_dated_codex_reset_is_read_on_that_day_only() {
    let now = january_2026_local_ms(15, 23, 0);
    let read = |time: &str, now| {
        let message = format!("■ You’ve hit your usage limit. Visit x or try again at {time}.");
        reset_in_zone(&message, now, ZONE)
    };
    let next_week = Some(january_2026_local_ms(22, 3, 1));
    assert_eq!(read("Jan 22nd, 2026 3:01 AM", now), next_week);
    assert_eq!(read("Jan 15th, 2026 3:01 AM", now), None);
    for time in [
        "Feb 30th, 2026 3:01 AM",
        "Jam 22nd, 2026 3:01 AM",
        "Jan 22nd, 2026",
    ] {
        assert_eq!(read(time, now), None, "{time}");
    }
}

#[test]
fn a_clock_that_has_just_passed_is_not_taken_for_tomorrow() {
    let message = "■ You’ve hit your usage limit. Try again at 3:01 AM.";
    let at = january_2026_local_ms(15, 3, 1);
    for (seconds, reset) in [
        (-60, Some(at)),
        (0, None),
        (30, None),
        (600, Some(january_2026_local_ms(16, 3, 1))),
    ] {
        assert_eq!(
            reset_in_zone(message, at + seconds * 1000, ZONE),
            reset,
            "{seconds}"
        );
    }
}

#[test]
fn a_five_hour_reset_read_just_after_it_passed_gives_no_time() {
    let now = january_2026_local_ms(15, 2, 31);
    for message in [
        "⎿  You've hit your 5-hour limit · resets 2:30am",
        "⎿  You've hit your session limit · resets 2:30am",
        "∷ Usage limit reached · set to continue automatically at 2:30am",
        "∷ Usage limit reached again · set to continue automatically at 2:30am",
        "  ⚠ Usage limit reached · limit resets 2:30am",
        "  ⚠ Usage limit reached · limit resets 2:30am · /upgrade for higher limits",
    ] {
        assert_eq!(reset_in_zone(message, now, ZONE), None, "{message}");
        let block = classify_screen(ProviderKind::Claude, message).unwrap();
        assert_eq!(block.with_reset_as_of(now).resets_at_ms, None, "{message}");
    }
}

#[test]
fn a_five_hour_reset_is_read_up_to_five_hours_ten_minutes_ahead() {
    let at = january_2026_local_ms(15, 8, 0);
    let five_hours_ten_before = at - (5 * 60 + 10) * 60_000;
    assert_eq!(
        reset_in_zone(&limit("8am"), five_hours_ten_before, ZONE),
        Some(at)
    );
    assert_eq!(
        reset_in_zone(&limit("8am"), five_hours_ten_before - 60_000, ZONE),
        None
    );
}

#[test]
fn a_weekly_reset_has_no_five_hour_bound() {
    assert_eq!(
        reset_in_zone(
            "⎿  You've hit your weekly limit · resets 2:30am",
            january_2026_local_ms(15, 2, 41),
            ZONE
        ),
        Some(january_2026_local_ms(16, 2, 30))
    );
}

const NO_RESPONSE_ADVICE: &str = "If a proxy or gateway on your network holds responses until they complete, raise API_TIMEOUT_MS or CLAUDE_STREAM_FIRST_BYTE_TIMEOUT_MS to wait longer.";

fn claude_network_failures() -> Vec<String> {
    let capacity =
        "Request rejected (429) · this may be a temporary capacity issue. If it persists, check";
    [
        "Unable to connect to API. Check your internet connection",
        "Unable to connect to API (ECONNRESET)",
        "Connection refused — a firewall or proxy may be blocking it (ConnectionRefused)",
        "Can't reach the API server — check your internet or DNS (ENOTFOUND)",
        "No internet route — check your connection or VPN (EHOSTUNREACH)",
        "Couldn't connect through your proxy (ERR_PROXY_TUNNEL) — the proxy refused the tunnel: check its credentials and that it allows this host",
        "Connection dropped (ECONNRESET)",
        "Request timed out",
        "Request timed out. Check your internet connection and proxy settings",
    ]
    .map(str::to_owned)
    .into_iter()
    .chain(["60s", "1m 30s", "3m, then 10m on the retry"].map(|waited| {
        format!("No response from API (waited {waited}). {NO_RESPONSE_ADVICE}")
    }))
    .chain(
        ["https://status.claude.com", "your inference gateway (127.0.0.1:8080)"]
            .map(|place| format!("{capacity} {place}.")),
    )
    .collect()
}

#[test]
fn a_claude_network_failure_or_capacity_429_is_unavailable_with_either_mark() {
    for failure in claude_network_failures() {
        for mark in ["⎿  ", "∷ "] {
            let message = format!("{mark}API Error: {failure}");
            assert_eq!(
                cause(ProviderKind::Claude, &message),
                Some(BlockCause::Unavailable),
                "{message}"
            );
        }
    }
}

#[test]
fn an_unmarked_quoted_or_continued_network_failure_is_not_a_block() {
    for failure in claude_network_failures() {
        let error = format!("API Error: {failure}");
        assert_unrecognized(&[
            &error,
            &format!("⏺ {error}"),
            &format!("● {error}"),
            &format!("> ∷ {error}"),
            &format!("∷ \"{error}\""),
            &format!("∷ `{error}`"),
            &format!("∷ The log said {error}"),
            &format!("∷ {error} That is what the old client printed."),
        ]);
    }
}

#[test]
fn a_network_failure_needs_its_prefix_its_code_and_its_own_wording() {
    assert_unrecognized(&[
        "  ⎿  Request timed out",
        "∷ Request timed out",
        "  ⎿  Connection refused — a firewall or proxy may be blocking it (ECONNREFUSED)",
        "∷ API Error: Connection dropped ()",
        "∷ API Error: Connection dropped (read ECONNRESET)",
        "∷ API Error: Unable to connect to API (ECONN-RESET)",
        "∷ API Error: Connection dropped (ECONNRESET). The response above may be incomplete.",
        "∷ API Error: Unable to connect to API: SSL certificate has expired",
        &format!("∷ API Error: No response from API (waited a while). {NO_RESPONSE_ADVICE}"),
    ]);
}

const REJECTED: &str = "∷ API Error: Request rejected (429) ·";
const GROUP_BUDGET: &str = "This request exceeds your group's budget. Ask your organization's admins\n  to raise it, or try again after it resets on November 1 at 00:00 UTC.";
const SERVER_TEXTS: [&str; 9] = [
    "rate limited",
    "Error",
    "{}",
    "status code (no body)",
    r#"{"type":"error","error":{"type":"rate_limit_error"}}"#,
    "Too Many Requests",
    "Sign in to Example Proxy",
    "spend limit reached · resets Dec 1",
    GROUP_BUDGET,
];

#[test]
fn a_claude_429_with_the_servers_own_text_is_unavailable() {
    for text in SERVER_TEXTS {
        let message = format!("{REJECTED} {text}");
        assert_eq!(
            cause(ProviderKind::Claude, &message),
            Some(BlockCause::Unavailable),
            "{message}"
        );
    }
}

#[test]
fn a_server_text_is_read_over_all_its_rows_up_to_six() {
    let rows = |count: usize| format!("{REJECTED} busy{}", "\n  still busy".repeat(count - 1));
    let block = classify_screen(ProviderKind::Claude, &rows(6)).unwrap();
    assert_eq!(block.reason.matches("busy").count(), 6, "{}", block.reason);
    assert_eq!(cause(ProviderKind::Claude, &rows(7)), None);
}

#[test]
fn a_time_in_a_server_text_is_not_a_reset() {
    let now = january_2026_local_ms(15, 1, 0);
    let claude = |text: &str| (ProviderKind::Claude, format!("{REJECTED} {text}"));
    for (provider, message) in [
        claude("try again at 11:59am"),
        claude("quota resets 11:59am · see docs"),
        claude("spend limit reached · resets 11:59am"),
        claude("spend limit reached · resets Dec 1"),
        (
            ProviderKind::Claude,
            "∷ API Error: 502 resets 11:59am · x. This is a server-side issue, usually temporary — try again in a moment. If it persists, check https://status.claude.com.".to_owned(),
        ),
        (
            ProviderKind::Codex,
            "■ unexpected status 503 Service Unavailable: try again at 11:59am · x, url: http://127.0.0.1/v1/responses".to_owned(),
        ),
    ] {
        let block = classify_screen(provider, &message).unwrap().with_reset_as_of(now);
        assert_eq!(block.cause, BlockCause::Unavailable, "{message}");
        assert_eq!(block.resets_at_ms, None, "{message}");
    }
}

#[test]
fn only_the_closing_advice_of_a_codex_sentence_with_a_variable_middle_gives_a_reset() {
    let now = january_2026_local_ms(15, 1, 0);
    let at = january_2026_local_ms(15, 15, 45);
    let next_day = january_2026_local_ms(16, 15, 45);
    for sentence in [
        "Upgrade to Plus,",
        "Visit the usage page,",
        "To get more access now, upgrade,",
    ] {
        for middle in ["try again at 11:59am · x", "resets 11:59am · see docs"] {
            for (closing, expected) in [
                ("try again later.", None),
                ("try again at 3:45 PM.", Some(at)),
                ("try again at Jan 16th, 2026 3:45 PM.", Some(next_day)),
            ] {
                let message =
                    format!("■ You've hit your usage limit. {sentence} {middle} or {closing}");
                let block = classify_screen(ProviderKind::Codex, &message).unwrap();
                assert_eq!(block.cause, BlockCause::Quota, "{message}");
                assert_eq!(
                    block.with_reset_as_of(now).resets_at_ms,
                    expected,
                    "{message}"
                );
            }
        }
    }
}

/// The hour and minute each quota sample states; the other quota samples give no
/// reset time.
const STATED_RESETS: [(&str, i32, i32); 14] = [
    ("agy/quota-documented-limit.txt", 18, 0),
    ("claude/quota-documented-again.txt", 2, 30),
    (
        "claude/quota-documented-spend-limit-session-reset.txt",
        15,
        45,
    ),
    ("claude/quota-real-auto-continue.txt", 2, 30),
    ("claude/quota-real-channel-spend-limit-screen.txt", 0, 34),
    ("claude/quota-real-footer-upgrade.txt", 2, 30),
    ("claude/quota-real-footer.txt", 2, 30),
    ("claude/quota-real-limit-line.txt", 2, 30),
    ("claude/quota-real-org-spend-limit-reset-screen.txt", 0, 31),
    ("claude/quota-real-screen.txt", 2, 30),
    ("claude/quota-synthetic-weekly-limit-note.txt", 2, 30),
    ("codex/quota-documented-model-limit.txt", 15, 45),
    ("codex/quota-documented-plus.txt", 15, 45),
    (DATED_SAMPLE, 3, 1),
];
const DATED_SAMPLE: &str = "codex/quota-real-dated-screen.txt";
const JANUARY_2_2027: i32 = 1 + 366;

#[test]
fn every_quota_sample_gives_the_reset_it_states() {
    let mut stated = 0;
    for sample in samples() {
        if sample.cause != Some(BlockCause::Quota) {
            continue;
        }
        let block = classify(sample.provider, &sample.text).unwrap();
        let at = STATED_RESETS
            .iter()
            .find(|(name, ..)| sample.path.ends_with(name))
            .map(|&(name, hour, minute)| {
                let day = match name {
                    DATED_SAMPLE => JANUARY_2_2027,
                    _ => 15,
                };
                january_2026_local_ms(day, hour, minute)
            });
        stated += usize::from(at.is_some());
        let now = at.unwrap_or_else(|| january_2026_local_ms(15, 1, 0)) - 3_600_000;
        assert_eq!(
            reset_in_zone(&block.reason, now, ZONE),
            at,
            "{}",
            sample.path
        );
    }
    assert_eq!(stated, STATED_RESETS.len());
}

#[test]
fn only_claudes_own_rows_at_the_left_edge_hold_a_server_text() {
    for text in SERVER_TEXTS {
        let message = format!("{REJECTED} {text}");
        let unmarked = message.trim_start_matches("∷ ");
        assert_unrecognized(&[
            unmarked,
            &format!("⎿  {unmarked}"),
            &format!("  {message}"),
            &format!("     {message}"),
            &format!("⏺ {unmarked}"),
            &format!("● {unmarked}"),
            &format!("⏺ {message}"),
            &format!("> {message}"),
            &format!("`{message}`"),
            &format!("∷ \"{unmarked}\""),
            &format!("∷ The log said {unmarked}"),
            &format!("The log said {message}"),
        ]);
    }
}

#[test]
fn an_empty_text_or_claudes_capacity_sentence_is_not_a_server_text() {
    let own = "this may be a temporary capacity issue";
    assert_unrecognized(&[
        REJECTED,
        &format!("{REJECTED} "),
        "∷ API Error: Request rejected (429)",
        &format!("{REJECTED} {own}"),
        &format!("{REJECTED} {own}. If it persists, ask your provider."),
        &format!("{REJECTED} {own}, said the log"),
        &format!("{REJECTED} this may be a\n  temporary capacity issue, said the log"),
        &format!("{REJECTED}\n  {own}. Try later."),
    ]);
}

const CLAUDE_LOGIN_FAILURES: [&str; 6] = [
    "Not logged in · Please run /login",
    "Login expired · Please run /login",
    "OAuth token revoked · Please run /login",
    "Please run /login · API Error: 401 OAuth access token has expired.",
    "Please run /login · API Error: 401 OAuth access token has expired. Obtain a new token or refresh your existing token.",
    "Please run /login · API Error: 401 Invalid authentication credentials",
];

#[test]
fn a_claude_login_failure_is_login_with_either_mark() {
    for failure in CLAUDE_LOGIN_FAILURES {
        for mark in ["⎿  ", "∷ "] {
            let message = format!("{mark}{failure}");
            assert_eq!(
                cause(ProviderKind::Claude, &message),
                Some(BlockCause::Login),
                "{message}"
            );
        }
    }
}

#[test]
fn an_unmarked_quoted_or_continued_login_failure_is_not_a_block() {
    for failure in CLAUDE_LOGIN_FAILURES {
        assert_unrecognized(&[
            failure,
            &format!("⏺ {failure}"),
            &format!("● {failure}"),
            &format!("> ∷ {failure}"),
            &format!("∷ \"{failure}\""),
            &format!("∷ `{failure}`"),
            &format!("∷ The log said {failure}"),
            &format!("∷ {failure} That is what the old client printed."),
        ]);
    }
}

#[test]
fn the_recorded_expired_login_is_one_message_wrapped_over_two_lines() {
    let screen = include_str!(
        "../../../../tests/fixtures/provider_blocks/claude/login-real-expired-screen.txt"
    );
    let block = classify_screen(ProviderKind::Claude, screen).unwrap();
    assert_eq!(block.cause, BlockCause::Login);
    assert_eq!(
        block.reason,
        "∷ Please run /login · API Error: 401 OAuth access token has expired. Obtain a new token or refresh your existing token."
    );
}

const CLOSING: &str =
    "This is a server-side issue, usually temporary — try again in a moment. If it persists, check";
const DROPPED: &str =
    "Connection dropped (ECONNRESET). Check the gateway set in ANTHROPIC_BASE_URL, then try again.";
const SLOW_ANSWER: &str = "Request timed out. If the API is slow to answer, or a proxy or gateway holds responses, set API_TIMEOUT_MS above";
const NO_DATA: &str = "Request timed out. No data arrived for more than 5 minutes. If a proxy or gateway on your network holds responses until they complete, set CLAUDE_STREAM_IDLE_TIMEOUT_MS above the limit in force (300000 by default, up to 1800000), and API_TIMEOUT_MS at least as high.";

fn gateway_server_errors() -> Vec<String> {
    let answers = [
        "500 Internal server error",
        "502 Bad Gateway",
        "503 no healthy upstream",
        "503 The model backend is restarting",
        "504 upstream request timeout",
        "599 x",
    ];
    let places = [
        "https://status.claude.com",
        "your inference gateway (127.0.0.1:8080)",
    ];
    answers
        .iter()
        .flat_map(|answer| places.map(|place| format!("API Error: {answer}. {CLOSING} {place}.")))
        .collect()
}

fn gateway_messages() -> Vec<String> {
    let limits = ["1", "4000", "the limit in force (600000 by default)"];
    let timeouts = limits.map(|limit| format!("∷ {SLOW_ANSWER} {limit}."));
    gateway_server_errors()
        .into_iter()
        .chain([format!("API Error: {DROPPED}")])
        .flat_map(|error| ["⎿  ", "∷ "].map(|mark| format!("{mark}{error}")))
        .chain(timeouts)
        .chain([format!("∷ {NO_DATA}")])
        .collect()
}

#[test]
fn a_claude_message_behind_a_gateway_is_unavailable() {
    for message in gateway_messages() {
        assert_eq!(
            cause(ProviderKind::Claude, &message),
            Some(BlockCause::Unavailable),
            "{message}"
        );
    }
}

#[test]
fn an_unmarked_quoted_or_continued_gateway_message_is_not_a_block() {
    for message in gateway_messages() {
        let (mark, text) = message.split_once(' ').unwrap();
        let text = text.trim_start();
        assert_unrecognized(&[
            text,
            &format!("⏺ {text}"),
            &format!("● {text}"),
            &format!("> {message}"),
            &format!("{mark} \"{text}\""),
            &format!("{mark} `{text}`"),
            &format!("{mark} The log said {text}"),
            &format!("{message} That is what the old client printed."),
        ]);
    }
}

#[test]
fn a_gateway_timeout_needs_its_mark_its_number_and_its_sentence() {
    assert_unrecognized(&[
        "  ⎿  Request timed out",
        &format!("  ⎿  {SLOW_ANSWER} 4000."),
        &format!("  ⎿  {NO_DATA}"),
        &format!("∷ {SLOW_ANSWER}."),
        &format!("∷ {SLOW_ANSWER} N."),
        &format!("∷ {SLOW_ANSWER} 4000ms."),
        &format!("∷ {SLOW_ANSWER} 4.5."),
        &format!("∷ {SLOW_ANSWER} a larger value."),
        &format!("∷ {SLOW_ANSWER} the limit in force."),
        &format!("∷ {SLOW_ANSWER} the limit in force (some by default)."),
        &format!("∷ {SLOW_ANSWER} the limit in force (600000."),
        &format!("  ⎿  {SLOW_ANSWER} the limit in force (600000 by default)."),
        &format!("∷ {}", NO_DATA.replace("5 minutes", "a few minutes")),
        &format!("∷ {}", NO_DATA.replace("300000", "the default")),
        "∷ Request timed out. No data arrived for more than 5 minutes.",
    ]);
}

#[test]
fn a_server_error_needs_a_5xx_code_a_message_and_the_closing_sentence() {
    let ending = format!("{CLOSING} https://status.claude.com.");
    let changed = ending.replace("usually temporary", "often temporary");
    for mark in ["⎿ ", "∷"] {
        assert_unrecognized(&[
            &format!("{mark} API Error: 502 Bad Gateway"),
            &format!("{mark} API Error: 502 Bad Gateway. {changed}"),
            &format!("{mark} API Error: 404 Not Found. {ending}"),
            &format!("{mark} API Error: 429 Too Many Requests. {ending}"),
            &format!("{mark} API Error: 600 Unknown. {ending}"),
            &format!("{mark} API Error: 5020 Bad Gateway. {ending}"),
            &format!("{mark} API Error: 502. {ending}"),
            &format!("{mark} API Error: 502 . {ending}"),
            &format!(
                "{mark} API Error: {}",
                DROPPED.replace("try again", "retry")
            ),
        ]);
    }
}

#[test]
fn block_table_covers_every_provider_and_marks_sources() {
    let table = fs::read_to_string(repository().join("docs/provider-blocks.md")).unwrap();
    let rows: Vec<Vec<&str>> = table
        .lines()
        .filter_map(|line| line.strip_prefix('|')?.strip_suffix('|'))
        .map(|line| line.split('|').map(str::trim).collect())
        .collect();
    for cause in [
        "quota",
        "login",
        "cli_missing",
        "start_failed",
        "unavailable",
    ] {
        for (_, _, provider) in PROVIDERS {
            let matching: Vec<_> = rows
                .iter()
                .filter(|row| row.len() == 5 && row[0] == cause && row[1] == provider)
                .collect();
            assert!(!matching.is_empty(), "no row for {cause} {provider}");
            for row in matching {
                assert!(
                    MARKS
                        .iter()
                        .chain(&["no sample"])
                        .any(|mark| row[4].starts_with(mark)),
                    "{cause} {provider} marks no sample source"
                );
                assert!(
                    !row[4].starts_with("documented") || row[4].contains("source:"),
                    "{cause} {provider} cites no source"
                );
            }
        }
    }
    for sample in samples() {
        let name = sample.path.strip_prefix(ROOT).unwrap();
        assert!(table.contains(&name[1..]), "the table omits {name}");
    }
    for row in [
        "Failed or rejected task result",
        "Approval dialog",
        "User cancel or pause",
        "Daemon stop, restart or runtime switch",
        "Agent text or code mentioning quota or login",
        "Old limit message replayed by a resumed session",
        "Pi MCP `needs sign-in`",
    ] {
        assert!(
            rows.iter().any(|cells| cells[0] == row),
            "no no-switch row: {row}"
        );
    }
}
