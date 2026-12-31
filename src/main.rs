use antislop::lean::{build_turn, cli, daemon, guide, mcp};
use antislop::{Error, Result};
use std::ffi::OsString;
use std::path::Path;

const HELP: &str = "\
antislop — a team of CLI agents working on your project

usage:
  antislop [chat] [options] [message]
  antislop help [TOPIC]       explain how antislop works; the topics are listed below
  antislop stop [--state DIR] [--force]
                              stop the daemon; --force cancels running work
  antislop activate --binary FILE [--conversation ID --task ID] [--config FILE] [--state DIR]
                              activate a checked runtime when current work finishes
  antislop activate --status [--request-id ID] [--state DIR]
                              show the durable activation result
  antislop activate --cancel --request-id ID [--state DIR]
                              cancel validation or a queued activation
  antislop bootstrap prepare --journal DIR --target FILE --candidate FILE
                              prepare to replace the installed program FILE by the
                              candidate; DIR is new and keeps copies of both
  antislop bootstrap publish|resume|cancel|restore --journal DIR --exclusions TEXT
                              replace it, go on after an interruption, give up, or
                              put the earlier program back; TEXT says which updaters
                              you stopped meanwhile, and each step asks you to confirm
  antislop bootstrap status --journal DIR
                              show how far the replacement is
  antislop init [--force]     write antislop.toml for the agent CLIs found on PATH
  antislop doctor [--config FILE] [--state DIR]
                              check the configuration and that every profile's CLI launches
  antislop setup agy          register antislop's MCP bridge in Agy's own MCP list (once)
  sudo antislop setup gemini  let Gemini reach antislop (once); replaces Gemini's settings
                              for the whole machine and keeps a copy of the earlier ones

With no message in a terminal it opens the TUI; with a message, or when
input is not a terminal, it prints the conversation line by line.

options:
  --config FILE        select a configuration file explicitly
  --state DIR          explicit runtime directory (default: global project state)
  --conversation ID    continue this conversation
  --new                start a new conversation
  --version [--json]   print the version and runtime capabilities

The user config directory follows ANTISLOP_CONFIG_DIR, then XDG_CONFIG_HOME/antislop,
then ~/.config/antislop. Runtime follows ANTISLOP_STATE_ROOT, then
XDG_STATE_HOME/antislop, then ~/.local/state/antislop. Linked worktrees share state.
";

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

/// The arguments after the program's name.
fn arguments() -> Result<Vec<String>> {
    let text = |argument: OsString| {
        argument.into_string().map_err(|argument| {
            let argument = argument.display();
            Error::Invalid(format!("the argument {argument} is not valid UTF-8"))
        })
    };
    std::env::args_os().skip(1).map(text).collect()
}

fn version(options: &[String]) -> Result<()> {
    match options {
        [] => {
            // The build identity tells two installs of one version apart
            // and matches what a running daemon reports.
            let build = std::env::current_exe()
                .ok()
                .and_then(|path| daemon::build_identity(&path).ok())
                .map(|identity| format!(" (build {})", &identity[..12.min(identity.len())]))
                .unwrap_or_default();
            println!("antislop {}{build}", env!("CARGO_PKG_VERSION"));
        }
        [json] if json == "--json" => println!("{}", daemon::version_info()),
        _ => return Err(Error::Invalid("usage: antislop --version [--json]".into())),
    }
    Ok(())
}

/// The project, configuration and state that an internal command works on.
fn places(args: &[String]) -> Result<[&Path; 3]> {
    match args {
        [_, project, config, state] => Ok([project, config, state].map(Path::new)),
        [command, ..] => Err(Error::Invalid(format!(
            "{command} requires PROJECT CONFIG STATE"
        ))),
        [] => Err(Error::Invalid("no command".into())),
    }
}

fn help(topic: Option<&String>) -> Result<()> {
    match topic {
        Some(topic) => print!("{}", guide::printed(topic)?),
        None => print!(
            "{HELP}\ntopics of antislop help, also in the app under ?:\n{}",
            guide::contents()
        ),
    }
    Ok(())
}

fn run() -> Result<()> {
    let args = arguments()?;
    match args.first().map(String::as_str) {
        Some("--version") => version(&args[1..]),
        Some("help" | "--help" | "-h") => help(args.get(1)),
        Some("__core") => {
            let [project, config, state] = places(&args)?;
            daemon::serve(project, config, state)
        }
        Some("__runtime_preflight") => {
            let [project, config, state] = places(&args)?;
            println!("{}", daemon::runtime_preflight(project, config, state)?);
            Ok(())
        }
        // Put before a build or a test by the agents of a code review.
        Some("__build") => std::process::exit(build_turn::run(&args[1..])?),
        // Started by Agy as its stdio MCP server; see `antislop setup agy`.
        Some("mcp-bridge") => mcp::bridge(),
        Some("setup") => cli::setup(&args[1..]),
        Some("init") => cli::init(&args[1..]),
        Some("doctor") => cli::doctor(&args[1..]),
        Some("stop") => cli::stop(&args[1..]),
        Some("bootstrap") => cli::bootstrap(&args[1..]),
        Some("activate") => cli::activate(&args[1..]),
        Some("chat") => cli::chat(&args[1..]),
        Some(command) if command.starts_with("__") => Err(Error::Invalid(format!(
            "unknown internal command: {command}"
        ))),
        _ => cli::chat(&args),
    }
}
