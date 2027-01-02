# Provider blocks

antislop starts the agent CLIs, such as Claude Code or Codex, and reads their
screens. When a CLI cannot go on because of its provider, for example because a
usage limit is reached, the turn can move to another agent, the fallback. This
document says which failures count and how each is recognised.

These words are used throughout:

- A **turn** is one task given to one agent CLI: antislop types a prompt and waits
  for the result.
- A **provider block** is a failure of the provider that lets the turn move on.
- A **stop** is a screen on which a CLI waits instead of working, such as a limit,
  a login or a dialog. `src/lean/native/stops.rs` finds it.
- The **gateway** is antislop's own MCP server. The CLI connects to it at its start
  and hands in its result through it.
- A **reminder** is what antislop types once into a CLI that is ready again but has
  not handed in its result.
- A **kept CLI** stays open after its turn, so the same agent gets its next prompt
  in the same session.

The help topic [When a provider stops](../src/lean/guide/fallback.md) says how
to configure it and what a switch does. The classifier is
`src/lean/native/blocks.rs` and the message shapes are in
`src/lean/native/blocks/shapes.rs`; a running session calls it from
`src/lean/native/session/detection.rs`, and which limit line counts is decided in
`src/lean/native/session/detection/heeded.rs`. A message that no shape matches in
full is not a block. Only `cli_missing`, `start_failed` and Claude's open limit
menu before a prompt need no such message.

A message longer than 2,000 characters (`MESSAGE_LIMIT`) is not matched, so it
is not a block. It is measured with repeated spacing collapsed: a screen message
as joined across the rows it wraps onto, a Pi error as the message inside its
HTTP error body when it has one. Nothing is cut to fit: when the joined rows are
over the limit, no shorter reading that ends at a row's end is matched instead.

## When a session records a block

Detection is off unless the turn's profile has a fallback chain
(`Session::set_fallback_available`); it then stays on for every profile of the
chain, the last one included. While on:

- A stop that `stops.rs` reports, or a CLI that exits, is a block only if a shape
  matches output printed since the prompt and the CLI has exited or is not
  working. The session watches for at most 2 s. A `quota` or `login` message
  counts wherever it stands in that output. For a run that failed before its
  prompt only a login screen counts here. Which limit line stops a CLI at all is
  under [Limit messages with a fallback](#limit-messages-with-a-fallback).
- A running turn also ends when a matching message is the last output of a CLI
  that is not working, before a reminder would be typed. A login screen shown
  before the CLI connected to the gateway ends it too. A message behind `⎿`,
  `∷` or `■` is no login screen there, as a resumed session replays it.
- Every screen CLI draws an input box over its footer. When the screen has one,
  what the CLI's last output is is judged from above it, and the CLI counts as
  working when the line right above the box is a work signal. A dialog's
  numbered choice is not an input box.
  - Claude Code, Codex and Agy: a rule, the line with the prompt glyph and a
    rule.
  - Gemini: the status row ending `? for shortcuts`, a rule, the mode row and
    the empty `Type your message` prompt.
  - OpenCode: the `┃` rows and the `╹▀…` edge below them. The `▣` line with the
    agent and model above the box does not count as output.
- Of the footer, which may hold the user's status line, two things count. A
  recognised message at its end is the CLI's last output, like one above the
  box, so a status line that repeats such a message is taken for it. A key hint
  says that the CLI is busy: `esc to interrupt` for Claude Code and Codex. Agy and Gemini
  have no box while `esc to cancel` shows on or below it, nor OpenCode while its
  footer shows `esc interrupt` or `[retrying`.
- `unavailable` further needs the ready prompt or input box, the message as the
  last output and no visible retry status line. That is a line that ends with the
  attempt or the wait it counts and is a CLI's status row: it has an interrupt key hint,
  starts with a braille or OpenCode `■⬝` spinner, is a `⎿ API Error` line, or
  starts at the left edge without the mark of a message, tool output or box.
  Wrapped messages and tool output that mention a retry therefore do not count.
  OpenCode's overload line is itself a retry line, so it records no block.
- `start_failed` is a CLI that exited, or never connected, before it took the
  prompt. It is restarted once before the turn switches. A CLI that fails before
  it takes its first prompt can switch like this whatever limit text it printed.
  It is also an Agy or Gemini launch that antislop refused because the CLI's
  one-time setup (`antislop setup agy`, `sudo antislop setup gemini`) is
  missing. No CLI runs then, so there is no startup restart. The setup is checked
  on every turn and the block is not remembered. A CLI whose executable is also
  missing is `cli_missing`.
- Pi's screen never makes a block. Its adapter error counts once Pi reports
  `agent_settled` without an abort and nothing followed the error; a Pi without
  that event counts once it is confirmed idle with the error as its last
  activity.
- Approval dialogs, cancellation, a stopped daemon and Pi's gateway connection
  never record a block.

### Limit messages with a fallback

A line **starts like a limit** when, after any spaces, box borders and `❯`, `⎿`
or `■` marks, it begins with one of these, in any letter case:

- Claude: `You've hit your 5-hour limit`, `You've hit your usage limit` or
  `You've hit your weekly limit`;
- Codex: `You've hit your usage limit` or `You have hit your usage limit`, here
  only right after a `■` at the left edge, where what a tool printed never stands;
- Agy, Gemini, OpenCode and Pi: `Error: quota exceeded`,
  `Error: rate limit exceeded` or `Error: 429`.

No other line does: not a session, plain, Opus, Sonnet or spend limit, a credit
balance message, a `∷` or `⚠` row, or the quota message of Agy, Gemini or
OpenCode. A line that starts like a limit may be text of an answer or of a tool,
so it does not count by itself.

- **Before the next prompt of a kept CLI** the session looks only while the limit
  menu, or a line that starts like a limit and was printed since the last prompt,
  is among the last 12 rows, or 24 for Codex. The limit then counts when the menu is open, or when
  the CLI is not working and a recognised limit message is its last output. This
  way a limit printed after a finished result can be noticed. Otherwise the
  prompt is typed, and a real limit then refuses it.
- **Before the first prompt** of a newly started or resumed CLI only an open
  limit menu counts, as any other limit line may be replayed history. A CLI that
  was not resumed also needs a line that starts like a limit among the last 12
  rows; without one the prompt is typed. Codex takes input before it has drawn the
  history, so the prompt waits while `Resuming session…` stands above its input
  line, for a minute at most. An old limit drawn after the prompt would count.
- **During a turn** a limit ends the turn when a recognised limit message is the
  last output of a CLI that is not working. Except with Pi, it also ends the turn
  when a line that starts like a limit is among the last 12 rows and either the
  limit menu is open, or the CLI has printed nothing for 10 s with no approval
  dialog open. Until then, other output below the line lets the turn go on.
  Without such a line neither the menu nor silence ends the turn.
- With a CLI other than Pi, a line that only starts like a limit, but is no
  complete recognised message, can so end a turn after 10 silent seconds with
  `[provider_limit]`. It stores no block and there is no switch.
- **Pi's** screen never makes a block. A limit line on it ends a turn only once
  Pi's adapter reports a final error.

A stored `quota` block takes a reset time only from the limit messages that end
the output, and in a turn only from those printed since the prompt. The open menu
before a prompt, below, is the exception. Of several messages that stand at the
end together, with only blank rows between them, the last one that gives a time
counts. A message that ends the footer below the input box counts as later than
those above the box. So a Claude weekly limit keeps its time when the
`∷ Usage limit reached · …` row follows it, as that row gives a time only for a
reset at most 5 h 10 min away.

A recognised limit message with other output below it switches and blocks for
5 minutes when the CLI exits. On a silent CLI it does so only while a line that
starts like a limit is among the last 12 rows; if the CLI still shows a work
mark, the turn then fails without a switch. Without such a line silence does not
end the turn: a session or spend limit with output below it, for example,
switches only when the run fails, such as when the CLI exits.

Claude's open limit menu stands below the message. In a running turn the menu
ends the turn only below a weekly, 5-hour or usage limit line; a recognised
message then switches, and the block lasts 5 minutes. Below other messages it
does not end a running turn. Before a prompt the block takes its time from a line
that starts like a limit. Without such a line, or when its time cannot be read,
the block lasts 5 minutes.

## An error no rule recognises

With a fallback configured, a running turn also ends at an error of the CLI's
own that no shape matches. The turn fails with that error, followed by the last
screen lines. The error has no `[provider_…]` marker, no block is stored, there
is no switch and the CLI is not restarted within the turn. Without this rule such
a turn would keep running, with at most a few reminders typed.

Only a line the CLI marks as an error counts:

- Claude Code: a line that starts with `∷` at the left edge, or with `⎿` at most
  two columns in, then optionally `Please run /login · `, then `API Error`
  followed by `:` or ` (`.
- Codex: a line at the left edge that starts with `■ `, except
  `■ Conversation interrupted`, which appears when you interrupt.

The rows the error wraps onto are joined as for a recognised message, with no
limit on their number. Agent text (`⏺`, `●`, `•`), other `⎿` tool output, `∷`
notices without `API Error`, `⚠` lines and unmarked text never count. Agy,
Gemini and OpenCode have no such mark and Pi reports through its adapter, so for
them such a failure ends no turn. The exception is a line that starts like a
limit, as described under
[Limit messages with a fallback](#limit-messages-with-a-fallback).

The turn ends when all of this holds, and still holds about 2 s later:

- the line was printed since the prompt;
- the CLI is not working, shows no retry status line and has no approval dialog
  open;
- the error is the last output above the input box or the ready prompt;
- no shape matches the whole of it. A recognised message keeps its block.

No reminder is typed during those 2 s. A turn with a single profile is left as it
is, reminders included: once those are used up it keeps running.

## How to read the table

- **Recognition** quotes the message shapes. `…` stands for a variable part.
  A leading `⎿`, `∷`, `⚠`, `■`, `✕`, `ℹ` or `┃` is part of the shape: the same
  words without it, quoted, or after other text do not match. Spacing and the
  form of the apostrophe are ignored, and a message the CLI wrapped below its
  `⎿`, `∷`, `■` or `ℹ` is joined first: indented lines, and for Codex, which
  does not indent them, unindented ones too. A message wrapped inside OpenCode's
  `┃` box is joined with the box's next rows.
- **Sample** says where the text comes from. Files are under
  `tests/fixtures/provider_blocks/`.
  - `real`: recorded by antislop. In the `…-screen.txt` samples the layout is the
    CLI's own and the provider response came from a local fake API (for a network
    failure: a closed local port, a local fake proxy or a local server that
    drops the connection or never answers), so they show how a CLI renders an
    error, not what a provider sends. Paths, ids and status lines are redacted. The Agy, Gemini and
    OpenCode network screens were recorded from the installed CLI in an empty
    home with a fake key.
  - `documented`: the message is from the CLI's documentation or installed
    source, cited after `source:`. The screen layout around it was not recorded.
  - `synthetic`: built for the test, not observed as a whole.
  - `no sample`: there is no text to match. Either no trustworthy message is
    known and nothing is recognised, or the cause is read from the state of the
    session, as for `start_failed`.
- **Action** says whether the block lets the turn switch.

Sources cited below (versions installed on 2026-12-25):
Claude Code errors page <https://code.claude.com/docs/en/errors>; Claude Code
2.1.358; codex-cli 0.180.0; agy 1.6.4; gemini-cli 0.74.1; OpenCode 1.19.3;
Pi (`@earendil-works/pi-ai`) 1.11.0; oMLX 0.8.9.

## Switch causes

| Cause | Provider | Recognition | Action | Sample |
| --- | --- | --- | --- | --- |
| quota | Claude | `⎿ You've hit your … limit · resets …`; `∷ Usage limit reached · set to continue automatically at …`; `⚠ Usage limit reached · limit resets …` | May switch; reset time read when stated | real: `claude/quota-real-limit-line.txt`, `claude/quota-real-auto-continue.txt`, `claude/quota-real-footer.txt`, `claude/quota-real-footer-upgrade.txt`, `claude/quota-real-screen.txt` |
| quota | Claude | `∷ Usage limit reached again · set to continue automatically at …` | May switch; reset time read when stated | documented: `claude/quota-documented-again.txt` (source: Claude Code binary; the `∷` mark is assumed from the recorded first-time line) |
| quota | Claude | `⎿ You've hit your weekly limit · resets Mon …` (also session, usage, Opus, Sonnet) | May switch; a dated reset gives no time | documented: `claude/quota-documented-weekly.txt` (source: errors page, "You've hit your session limit") |
| quota | Claude | `⎿` or `∷`, then `You've hit your …` for `monthly spend limit`, `individual spend limit`, `org's monthly spend limit`, `team's shared budget` or `channel's monthly spend limit`, where usage-based billing says `usage limit` for `spend limit`; optionally `· raise it at …`, `· ask your admin for a higher limit`, `· visit … to raise it`, `· ask your admin to raise it at …` or `· an org owner or channel manager can raise it in the channel's Claude settings`; optionally then `· your … limit resets …` | May switch; reset time read when stated | documented: `claude/quota-documented-spend-limit-monthly.txt`, `claude/quota-documented-spend-limit-individual.txt`, `claude/quota-documented-spend-limit-org.txt`, `claude/quota-documented-spend-limit-team.txt`, `claude/quota-documented-spend-limit-channel.txt`, `claude/quota-documented-usage-limit-individual.txt`, `claude/quota-documented-spend-limit-session-reset.txt` (source: errors page, "You've hit your monthly spend limit"; it shows no mark, so `⎿` and `∷` are assumed) |
| quota | Claude | the same messages as Claude Code 2.1.358 draws them: the raise page may be `clau.de/usage-credits`, and a second row may follow: `Your … limit resets …`, `/upgrade to increase your usage limit.`, `Your admin can enable extra usage at ….`, `/usage-credits to adjust your monthly spend limit.` or `/usage-credits to request more usage from your admin.` | May switch; reset time read when stated | real: `claude/quota-real-spend-limit-screen.txt`, `claude/quota-real-org-spend-limit-screen.txt`, `claude/quota-real-org-spend-limit-reset-screen.txt`, `claude/quota-real-channel-spend-limit-screen.txt` (the `429` and its limit headers came from a local fake API, with a fake OAuth token and, for all but the reset screen, a made-up plan in a fake credentials file; the message and the screen are Claude's own). The two `/usage-credits` rows were not observed; their text is from the Claude Code binary |
| quota | Claude | a weekly, 5-hour or plain limit message with `/upgrade …`, `Your admin can …` or one of the two `/usage-credits …` rows above as its second row | May switch; reset time read when stated | synthetic: `claude/quota-synthetic-weekly-limit-note.txt` (this layout was not observed: no recording shows a note below a weekly or 5-hour limit, and a web search found none. The texts are from the Claude Code binary and, for `/upgrade …` and `Your admin can …`, from recorded spend limit screens) |
| quota | Claude | `⎿` or `∷`, then `Credit balance is too low` or `Credit balance too low · Add funds: https://platform.claude.com/settings/billing` | May switch; no reset time | documented: `claude/quota-documented-credit-balance.txt`, `claude/quota-documented-credit-balance-add-funds.txt` (source: errors page, "Credit balance is too low"; it shows no mark) |
| quota | Claude | `⎿ Credit balance too low · Add funds: https://platform.claude.com/spending/billing`, the page Claude Code 2.1.358 names on screen | May switch; no reset time | real: `claude/quota-real-credit-balance-screen.txt` (a local fake API answered `400` to a fake API key; the message and the screen are Claude's own) |
| quota | Codex | `■ You've hit your usage limit.`, alone or with `Try again at …` or `Try again later.`; or with its `Upgrade to`, `Visit` or `To get more access now` sentence and `try again …` | May switch; reset time read | documented: `codex/quota-documented-plus.txt`, `codex/quota-documented-plain.txt` (source: codex-cli binary) |
| quota | Codex | `■ You’ve hit your usage limit. Upgrade to …, visit … or try again at Jan 2nd, 2027 3:01 AM.`, as codex-cli 0.180.0 draws it: with `’`, wrapped to the left edge and over an input line without rules | May switch; reset time read | real: `codex/quota-real-dated-screen.txt` |
| quota | Codex | `■ You've hit your usage limit for …. Switch to another model now, or try again …` | May switch; reset time read | documented: `codex/quota-documented-model-limit.txt` (source: codex-cli binary) |
| quota | Agy | `You've reached your quota limit.`, optionally `Resets ….` | May switch; reset time read when it is a clock time | documented: `agy/quota-documented-limit.txt` (source: agy binary) |
| quota | Gemini | `Usage limit reached for ….` (a model name, or `all Pro models`) together with `/model to switch models.` | May switch; no reset time (the dialog states it on another line) | documented: `gemini/quota-documented-dialog.txt` (source: gemini-cli bundle) |
| quota | OpenCode | `Free usage exceeded, subscribe to Go [retrying … attempt #…]` | May switch; no reset time | documented: `opencode/quota-documented-free-tier.txt` (source: opencode binary) |
| quota | Pi | adapter error `You have hit your ChatGPT usage limit (… plan). Try again in ~… min.` | May switch; a relative wait gives no time | documented: `pi/quota-documented-chatgpt.txt` (source: pi-ai `openai-codex-responses.js`) |
| login | Claude | `⎿` or `∷`, then `Not logged in · Please run /login`, `Login expired · Please run /login` or `OAuth token revoked · Please run /login`; `⎿ Invalid API key · Fix external API key` | May switch | documented: `claude/login-documented-not-logged-in.txt`, `claude/login-documented-expired.txt`, `claude/login-documented-token-revoked.txt`, `claude/login-documented-invalid-key.txt` (source: errors page, "Authentication errors"; it shows no mark, so `⎿` and `∷` are assumed from the recorded screens) |
| login | Claude | `⎿ Not logged in · Please run /login` above the input box | May switch | real: `claude/login-real-not-logged-in-screen.txt` |
| login | Claude | `⎿` or `∷`, then `Please run /login · API Error: 401 OAuth access token has expired.`, optionally `Obtain a new token or refresh your existing token.`; or `Please run /login · API Error: 401 Invalid authentication credentials` (both on the errors page, "OAuth token revoked or expired" and "API Error: 401 Invalid authentication credentials") | May switch | real: `claude/login-real-expired-screen.txt`, `claude/login-real-invalid-credentials-screen.txt` (the `401` and the message after it came from a local fake API, with a fake OAuth token; the wrapping, the `∷` mark, the text before `401` and the rest of the screen are Claude's own) |
| login | Claude | `Select login method:` together with `1. Claude account with subscription…` | May switch | documented: `claude/login-documented-select-method.txt` (source: Claude Code binary) |
| login | Codex | `■ Your access token could not be refreshed. Please log out and sign in again.` (and the signed-out variant); the two-line onboarding `Sign in with ChatGPT to use Codex …` | May switch | documented: `codex/login-documented-token.txt`, `codex/login-documented-onboarding.txt` (source: codex-cli binary) |
| login | Agy | `Welcome to the Antigravity CLI. You are currently not signed in.` (or `Welcome back! …`) | May switch | real: `agy/login-real-select-method.txt` |
| login | Gemini | the sign-in box's foot: `Terms of Services and Privacy Notice for Gemini CLI` together with `(Use Enter to select)` | May switch | real: `gemini/login-real-auth-box.txt` |
| login | OpenCode | not recognised: its authentication errors vary by provider and none was recorded | No switch | no sample |
| login | Pi | adapter error `No API key for provider: …` | May switch | documented: `pi/login-documented-no-key.txt` (source: pi-ai `api/*.js`) |
| cli_missing | Claude | not a message: the launch error `No such file or directory (os error 2)` alone does not prove it; confirmed by looking up the executable | May switch once the lookup fails | real: `codex/none-real-spawn-error.txt` (recorded from Codex and Pi, none from Claude) |
| cli_missing | Codex | confirmed by looking up the executable, never by text | May switch once the lookup fails | real: `codex/none-real-spawn-error.txt` |
| cli_missing | Agy | confirmed by looking up the executable, never by text | May switch once the lookup fails | real: `codex/none-real-spawn-error.txt` (recorded from Codex and Pi; the text is provider-independent) |
| cli_missing | Gemini | confirmed by looking up the executable, never by text | May switch once the lookup fails | real: `codex/none-real-spawn-error.txt` (recorded from Codex and Pi; the text is provider-independent) |
| cli_missing | OpenCode | confirmed by looking up the executable, never by text | May switch once the lookup fails | real: `codex/none-real-spawn-error.txt` (recorded from Codex and Pi; the text is provider-independent) |
| cli_missing | Pi | confirmed by looking up the executable, never by text | May switch once the lookup fails | real: `codex/none-real-spawn-error.txt` (also recorded from Pi) |
| start_failed | Claude | not a message: the CLI ended or never connected before it took a prompt (`Session::failed_before_start`) | May switch | no sample |
| start_failed | Codex | as for Claude, from the session's state | May switch | no sample |
| start_failed | Agy | as for Claude, from the session's state; also a launch refused because `antislop setup agy` was not run, which is checked on every turn and not remembered | May switch | no sample |
| start_failed | Gemini | as for Claude, from the session's state; also a launch refused because `sudo antislop setup gemini` was not run, which is checked on every turn and not remembered | May switch | no sample |
| start_failed | OpenCode | as for Claude, from the session's state | May switch | no sample |
| start_failed | Pi | as for Claude, from the session's state | May switch | no sample |
| unavailable | Claude | `⎿` or `∷`, then `API Error: …` for `Repeated 529 Overloaded errors. …`, `529 Overloaded. …` or `500 Internal server error. …`, ending `check https://status.claude.com.` or `check your inference gateway (…).`; `API Error: Server is temporarily limiting requests (not your usage limit)` | May switch | documented: `claude/unavailable-documented-overloaded.txt`, `claude/unavailable-documented-internal.txt`, `claude/unavailable-documented-throttled.txt` (source: errors page, "Server errors") |
| unavailable | Claude | the `∷` form with the gateway ending, above the input box | May switch | real: `claude/unavailable-real-internal-screen.txt`, `claude/unavailable-real-overloaded-screen.txt`, `claude/unavailable-real-repeated-overloaded-screen.txt` |
| unavailable | Claude | `⎿` or `∷`, then `API Error: …`, a status code from 500 to 599, the server's own text and `. This is a server-side issue, usually temporary — try again in a moment. If it persists, check …`, ending like the server errors above. The errors page says Claude Code shows the code and the server's message for any 5xx response | May switch | real: `claude/unavailable-real-bad-gateway-screen.txt` (`502`), `claude/unavailable-real-no-healthy-upstream-screen.txt` (`503`), `claude/unavailable-real-upstream-timeout-screen.txt` (`504`). A local fake API answered with the status and its text (an HTML page titled `502 Bad Gateway`, or a plain-text `no healthy upstream` or `upstream request timeout`); the rest of the message and the screen are Claude's own |
| unavailable | Claude | `⎿` or `∷`, then `API Error: Connection dropped (…). Check the gateway set in ANTHROPIC_BASE_URL, then try again.`, which Claude Code shows when `ANTHROPIC_BASE_URL` names another host | May switch | real: `claude/unavailable-real-gateway-dropped-screen.txt` (a local server reset the connection after the request; the message and the screen are Claude's own) |
| unavailable | Claude | `∷ Request timed out. If the API is slow to answer, or a proxy or gateway holds responses, set API_TIMEOUT_MS above ….`, where `…` is a whole number or `the limit in force (… by default)`. Never behind `⎿`, where `Request timed out` can be tool output | May switch | real: `claude/unavailable-real-request-timed-out-screen.txt` (a local server never answered, with `API_TIMEOUT_MS=4000`), `claude/unavailable-real-timed-out-default-limit-screen.txt` (a local server sent the headers of a response and nothing more, with default timeouts and `CLAUDE_CODE_MAX_RETRIES=1`); the message and the screen are Claude's own |
| unavailable | Claude | `∷ Request timed out. No data arrived for more than … minutes. If a proxy or gateway on your network holds responses until they complete, set CLAUDE_STREAM_IDLE_TIMEOUT_MS above the limit in force (… by default, up to …), and API_TIMEOUT_MS at least as high.`, where each `…` is a whole number. Never behind `⎿` | May switch | real: `claude/unavailable-real-no-data-arrived-screen.txt` (a local server never answered, with default timeouts and `CLAUDE_CODE_MAX_RETRIES=1`; the message and the screen are Claude's own) |
| unavailable | Claude | `⎿` or `∷`, then `API Error: …` for a network failure: `Unable to connect to API. Check your internet connection`; `Unable to connect to API (…)`; `Connection refused — a firewall or proxy may be blocking it (…)`; `Can't reach the API server — check your internet or DNS (…)`; `No internet route — check your connection or VPN (…)`; `Couldn't connect through your proxy (…) — the proxy refused the tunnel: check its credentials and that it allows this host`; `Connection dropped (…)`; `Request timed out`, optionally `. Check your internet connection and proxy settings`; `No response from API (waited …). If a proxy or gateway on your network holds responses until they complete, raise API_TIMEOUT_MS or CLAUDE_STREAM_FIRST_BYTE_TIMEOUT_MS to wait longer.`, where the wait may read `3m, then 10m on the retry`. `(…)` holds one error code of ASCII letters, digits and underscores | May switch | documented: `claude/unavailable-documented-unreachable.txt`, `claude/unavailable-documented-unreachable-code.txt`, `claude/unavailable-documented-dns.txt`, `claude/unavailable-documented-no-route.txt`, `claude/unavailable-documented-connection-dropped.txt`, `claude/unavailable-documented-timed-out.txt`, `claude/unavailable-documented-timed-out-connection.txt`, `claude/unavailable-documented-no-response.txt` (source: errors page, "Unable to connect to API", "Request timed out", "No response from API") |
| unavailable | Claude | the `∷` form of a refused connection and of a proxy that refuses the tunnel, above the input box | May switch | real: `claude/unavailable-real-connection-refused-screen.txt` (closed local port), `claude/unavailable-real-proxy-screen.txt` (local fake proxy answering `403`); the whole screen text is the CLI's own |
| unavailable | Claude | `⎿` or `∷`, then `API Error: Request rejected (429) · this may be a temporary capacity issue. If it persists, check …`, ending like the server errors above. It is not a quota: the errors page calls it a temporary capacity issue of the provider, gateway or proxy | May switch | real: `claude/unavailable-real-rate-limit-screen.txt` (a local fake API answered `429` with an HTML page without a title, until Claude's retries ran out; the message is the CLI's own) |
| unavailable | Claude | `∷ API Error: Request rejected (429) · …`, where `…` is the server's own text: its message or body, the title of a proxy's HTML page or a gateway's spend cap. The text before it is Claude's own. Only behind `∷` at the left edge of the screen, never behind `⎿`. The text may wrap over up to six rows and ends with the message's own indented rows; it must not start with `this may be a temporary capacity issue`. A spend cap is `unavailable` too, not `quota`; the stored reason names it. A time or date in the text is not read, as under [Reset times](#reset-times), so the block lasts 5 minutes | May switch; no reset time | real: `claude/unavailable-real-server-429-screen.txt` (a local fake API answered `429` with the message `rate limited`, which is the text after the `·`; the rest of the message and the screen are Claude's own). documented: `claude/unavailable-documented-too-many-requests.txt` (source: errors page, "Request rejected (429)"), `claude/unavailable-documented-gateway-spend-limit.txt`, `claude/unavailable-documented-gateway-group-budget.txt` (source: errors page, "Spend limit reached", which shows each cap without Claude's words before it). Claude Code 2.1.358 drew these three texts behind those words when a local fake API sent them |
| unavailable | Codex | `■ Selected model is at capacity. Please try a different model.`; `■ exceeded retry limit, last status: 429 …` or `503 …` | May switch | documented: `codex/unavailable-documented-capacity.txt`, `codex/unavailable-documented-retry-limit.txt` (source: codex-cli binary) |
| unavailable | Codex | `■ Selected model is at capacity. …`; `■ unexpected status 503 Service Unavailable: …, url: …`, optionally with `cf-ray` and `request id`; `■ We're currently experiencing high demand, which may cause temporary errors.` (HTTP 500) | May switch | real: `codex/unavailable-real-capacity-screen.txt`, `codex/unavailable-real-503-screen.txt`, `codex/unavailable-real-500-screen.txt` |
| unavailable | Codex | `■ stream disconnected before completion: …` for `stream closed before response.completed`, `idle timeout waiting for SSE` or `Transport error: network error: error decoding response body` | May switch | real: `codex/unavailable-real-stream-closed-screen.txt`, `codex/unavailable-real-stream-closed-narrow-screen.txt` (44 columns, wrapped), `codex/unavailable-real-idle-timeout-sse-screen.txt`, `codex/unavailable-real-transport-error-screen.txt` |
| unavailable | Codex | `■ stream disconnected before completion: idle timeout waiting for websocket` | May switch | documented: `codex/unavailable-documented-idle-timeout-websocket.txt` (source: codex-cli binary) |
| unavailable | Agy | `Our servers are experiencing high traffic right now, please try again in a minute.` | May switch | documented: `agy/unavailable-documented-traffic.txt` (source: agy binary) |
| unavailable | Gemini | `We are currently experiencing high demand….` (alone, for a model name, or for `all Pro models`) together with `/model to switch models.` | May switch | documented: `gemini/unavailable-documented-demand.txt`, `gemini/unavailable-documented-demand-pro.txt` (source: gemini-cli bundle) |
| unavailable | Agy | `⚠ There was a network issue connecting to the server, please try again.` together with `Error ID: …`, after its 9 attempts | May switch | real: `agy/unavailable-real-network-screen.txt`; retrying: `agy/none-real-retrying-screen.txt` |
| unavailable | Gemini | `✕ [API Error: exception TypeError: fetch failed sending request]`, with or without the `ℹ This request failed. …` note below it, after its last attempt (3 on the default model, 10 on a chosen one) | May switch | real: `gemini/unavailable-real-fetch-failed-screen.txt`; retrying: `gemini/none-real-retrying-screen.txt` |
| unavailable | OpenCode | `┃ Cannot connect to API: Unable to connect. Is the computer able to access the url?` (refused); `┃ Cannot connect to API: The socket connection was closed unexpectedly. For more information, pass …` (dropped); both after its 5 retries | May switch | real: `opencode/unavailable-real-connect-screen.txt`, `opencode/unavailable-real-socket-screen.txt`; retrying: `opencode/none-real-retrying-screen.txt` |
| unavailable | OpenCode | `Provider is overloaded [retrying … attempt #…]` | No switch: the line is a retry status | documented: `opencode/unavailable-documented-overloaded.txt` (source: opencode binary) |
| unavailable | Pi | adapter errors: connection refused, `terminated: other side closed (UND_ERR_SOCKET)`, `409` model busy while unload is pending, model being unloaded | May switch | real: `pi/unavailable-real-connection-refused.txt`, `pi/unavailable-real-socket-closed.txt`, `pi/unavailable-real-model-busy.txt`, `pi/unavailable-real-model-unloading.txt` |
| unavailable | Pi | **Local-model memory** (separate entry `PI_LOCAL_MEMORY`): Metal out of memory, oMLX prefill guard, oMLX mid-prefill abort | May switch | real: `pi/unavailable-real-metal-memory.txt`, `pi/unavailable-real-prefill-guard.txt`, `pi/unavailable-real-mid-prefill.txt` (the last two are excerpts) |
| unavailable | Pi | **Local-model memory**: the oMLX prefill guard inside `400: {"message": …}` | May switch | synthetic: `pi/unavailable-synthetic-prefill-guard-http.txt` |

In the Codex `stream disconnected` samples the message and the layout are the
CLI's own: the local server sent no error text and only lost the connection. It
closed the stream after `response.created`, sent nothing more until Codex's idle
timeout (set to 3 s), or closed in the middle of a chunk. The recordings set
`stream_max_retries = 1`. Only these reasons are matched after that prefix: it
also opens failures that are no outage, such as
`Incomplete response returned, reason: content_filter`.

A local model that runs out of memory counts as `unavailable` too, because the
agent cannot go on with that provider. To change that, remove `PI_LOCAL_MEMORY` and
its samples.

## What does not switch

Two rows name an exception that does switch.

| Case | What keeps it out |
| --- | --- |
| Failed or rejected task result | It is not a provider message; no shape matches it |
| Approval dialog | No shape matches a dialog; checked against every recorded one in `tests/fixtures/approvals/` |
| CLI still working or retrying | `esc to interrupt` in the footer or a work signal right above the input box; a retry status line also keeps out an `unavailable` block, though not a `quota` one (OpenCode's free-usage line is a retry line and switches). Recorded in `claude/none-real-working-screen.txt`, `claude/none-real-retrying-screen.txt`, `claude/none-real-retrying-refused-screen.txt` (closed local port), `claude/none-real-retrying-rate-limit-screen.txt` (the retry line is Claude's own, the `429` came from a local fake API), `claude/none-real-retrying-bad-gateway-screen.txt` (the `502` came from a local fake API), `claude/none-real-retrying-timed-out-screen.txt` (a local server never answered, with `API_TIMEOUT_MS=4000`) and `codex/none-real-reconnecting-screen.txt` |
| Codex waiting for a network | No shape matches `Reconnecting... waiting for network`; recorded against a closed local port in `codex/none-real-waiting-for-network-screen.txt` |
| User cancel or pause | No shape matches the runtime's or the CLI's cancellation text |
| Daemon stop, restart or runtime switch | These are the runtime's own states, never classified |
| Agent text or code mentioning quota or login | Only complete messages make a block, with their mark where they have one; for example `pi/none-real-screen-prose.txt`. A quoted limit message counts only as [Limit messages with a fallback](#limit-messages-with-a-fallback) says; a whole one can still switch (see [Known limits](#known-limits)). Pi's screen never makes a block |
| Old limit message replayed by a resumed session | The caller passes only lines printed since the prompt, as `stops.rs` counts them |
| Pi MCP `needs sign-in` | It reports the antislop gateway, not a provider login; no shape matches it |

## Reset times

Only a limit message the CLI wrote itself gives a reset time: these are the
`quota` messages. Any other block has none, so it lasts 5 minutes, even when its
text names a time. Which `quota` message gives the time is under
[Limit messages with a fallback](#limit-messages-with-a-fallback). A server's,
gateway's or proxy's text, as in Claude's `429` or `5xx` answer or Codex's
`unexpected status 503`, therefore cannot make a block longer. In Codex's
`Upgrade to`, `Visit` and `To get more access now` sentences the words in the
middle may come from the server too, so only the closing `try again at …` is
read.

In a limit message, `resets …`, `… automatically at …` and `try again at …` are
read when they are a clock time (`2:30am`, `3:45 PM`), with no zone or with this
machine's IANA zone, or such a time after a whole date as Codex prints it for
another day (`Jan 2nd, 2027 3:01 AM`). Without a date the next occurrence is used.
There is no time for another zone, a date without its year or any other form. Nor
is there one for a clock that passed less than 10 min ago, as the reset is due
now, or for a 5-hour limit whose next occurrence is
more than 5 h 10 min away: its reset has just passed. A 5-hour limit is one
named `5-hour limit` or `session limit`, or shown by Claude's
`Usage limit reached ·` or `Usage limit reached again ·` lines.

A blocked profile is remembered until its reset time, or for 5 minutes when
there is none (`UNKNOWN_RESET_WAIT`). A missing setup is not remembered.

## Known limits

- A single profile's turn that shows an unrecognised error can keep running
  until you cancel it.
- An unrecognised error of Agy, Gemini, OpenCode or Pi ends no turn by itself.
  The exception is a line that starts like a limit: it ends a turn of Agy, Gemini
  or OpenCode after 10 s of silence, and of Pi once its adapter reports a final
  error.
- An unrecognised error that holds a blank line, or in Claude Code wraps to an
  unindented row, does not end the turn: the rows after it count as more output.
- Tool output and agent text that show a line exactly as the CLI marks its own
  errors cannot be told from them.
- A screen line that repeats a whole message with its mark cannot be told from
  the CLI's own: for example a tool that prints
  `Not logged in · Please run /login` behind `⎿`. A bare `Not logged in` behind
  `⎿` does not match.
- A whole limit message quoted as the very last output, with its leading mark
  where it has one, cannot be told from a real one: for example
  `⎿  You've hit your weekly limit · resets 11:59pm` at the end of a file an
  agent printed. The turn moves to the fallback, and the profile is passed over
  for the whole project until the quoted time (up to about a day away), or for
  5 minutes when no time can be read. There is no command to clear a block. To
  use the profile sooner, see the paragraph "To use a blocked profile's provider
  sooner" under [When a provider stops](../src/lean/guide/fallback.md).
- A quoted limit message with other output below it can still switch, and blocks
  the profile for 5 minutes, when the CLI exits. With a line that starts like a
  limit it can also do so when the CLI goes silent for 10 s with no work mark. No
  recording shows which rows a CLI prints when it exits after a real limit, so
  requiring the message to be the last output could lose real switches. That is
  why an exit still switches.
- There is no recording of Claude's open limit menu, of a weekly limit with the
  automatic-continue rows, or of a note below a weekly or 5-hour limit.
- Shapes marked `documented` may render differently on screen than assumed. Then
  nothing matches and there is no switch.
- The screen layouts of Agy's and Gemini's quota and overload messages were not
  verified.
- Of Agy's, Gemini's and OpenCode's network failures only a refused and a
  dropped connection were recorded. A CLI that words another one differently,
  such as a failed name lookup, a TLS error or a stream cut off after it began,
  is not recognised. Agy was recorded with a Gemini API key, not a signed-in
  account.
- Agy's and Gemini's network messages are matched only when each stands on
  the rows of its recorded sample: in a terminal narrow enough to wrap them there is no switch.
- Gemini with its shortcuts hint hidden shows no `? for shortcuts` row; its
  retry is then told from the spinner right above the input box.
- Claude's `… The response above may be incomplete.` messages are not
  recognised: they report one answer cut off midway.
- Claude's certificate errors are not recognised.
- These messages of the errors page's "Usage limits" section are not recognised:
  the Claude apps gateway's caps (`spend limit reached`, `spend limit
  unavailable` and `This request exceeds your group's budget`) when they are
  shown without `API Error: Request rejected (429) · ` before them; `Usage
  credits required for 1M context`; the unanswered usage-credits prompt (`Fable limit
  reached · continuing on …`, `Fable … now uses usage credits · …` and `Claude
  stopped here because Fable … now requires usage credits.`); `Could not update
  your spend limit` and `Could not remove your spend limit`, which report a
  change you made, not a refused turn; and the warning `You've used …% of your
  session limit · resets …`, which refuses nothing.
- Claude Code 2.1.358 also drew these, which the page does not list and which are
  not recognised: `You're out of usage credits`, `Your group's usage limit is set
  to $0 · ask your admin for a higher limit`, `Your usage allocation has been
  disabled by your admin · ask your admin for a higher limit` and `Your seat type
  doesn't include usage credits`. Where a `Usage limit reached ·` line follows,
  that line is recognised.
- A spend-limit message with another second row than the listed ones still
  matches when the run fails, but does not by itself end a turn that keeps
  running.
- Claude's `Please run /login · API Error: …` is recognised only with the two
  `401` messages above. A gateway's own message there is not.
- A Claude `429` with the server's own text is not recognised, and there is no
  switch, when the text takes the message over six screen lines (about 700
  characters at 120 columns), holds a blank line or wraps to a row that starts
  with a mark such as `>` or `•`. Neither is it recognised behind `⎿`.
- Claude's `No response from API` message was not observed on screen. Behind a
  custom `ANTHROPIC_BASE_URL`, Claude Code 2.1.358 with default timeouts and
  `CLAUDE_CODE_MAX_RETRIES=1` ended a request that was never answered with
  `No data arrived …` after 10 minutes, and a response that stopped after its
  headers with `set API_TIMEOUT_MS above the limit in force …` after 15.
- Of Claude's `Request timed out` messages without `API Error: ` only the two
  longer sentences in the table are recognised. `∷ Request timed out` alone is
  not, though the errors page shows those words without a mark: it was not
  recorded on screen. Neither is another wording of the advice, of which the
  Claude Code binary holds parts, nor the errors page's `API Error: Stream idle
  timeout - no chunks received`.
- A Claude `5xx` answer is recognised only with the closing sentence that names
  `https://status.claude.com` or the gateway. The errors page says Amazon
  Bedrock, Google Cloud's Agent Platform and Microsoft Foundry configurations
  name that provider's service status instead.
- A message that wraps over more than six screen lines is not joined and so not
  matched. This can happen with a long server's text in a `5xx` answer, or with
  any long message in a narrow terminal. A blank line inside a server's text
  hides the rest of it from the rules for a rejected request (`429`) and for
  errors without a known shape.
- A real message over 2,000 characters, such as a `503` with a long response
  body, is not recognised. Neither is a shorter one followed at once by rows that
  are joined to it and take it past 2,000 characters, which needs a terminal
  wider than about 330 columns.
- Only the recorded input box is understood. A box holding more than one line, a
  rule with a title in it, or any line between an error and the box other than
  Gemini's note and OpenCode's `▣` line means no switch for `unavailable`.
- Codex's `■ stream disconnected before completion: …` is recognised only with
  the reasons in the table. An `unexpected status` other than 503 is not
  recognised.
- With no reachable server, codex-cli 0.180.0 shows
  `Reconnecting... waiting for network` and does not give up: it was still doing
  so after 13 minutes, with no final message, so there is no switch. Its
  source retries a failed connection without limit while the feature
  `unbounded_connection_retries` is on, which it is by default.
- Readiness reminders of Agy, Gemini and OpenCode still look for a bare prompt as
  the last line, so none is typed while they show one of the input boxes described
  above. Codex gets one once it has printed nothing for 5 s.
- Agy's quota and overload messages, Gemini's dialogs, OpenCode's retry lines
  and the login screens have no leading mark, so agent text that puts such a
  whole message (both lines, where two are required) alone on a line would
  match. So would agent text or a prompt that repeats a network message with its
  mark as the whole line.
