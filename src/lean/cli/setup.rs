//! `antislop setup`: the one-time setup that an agent CLI needs before antislop
//! can start it, and that only the user should do, because it changes how that
//! CLI works on the whole machine.

use crate::lean::launch::providers::gemini::{settings_text, system_settings_path};
use crate::lean::mcp;
use crate::{Error, Result, require};
use std::fs;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn setup(args: &[String]) -> Result<()> {
    match args {
        [target] if target == "agy" => {
            set_up_agy()?;
            println!(
                "agy now starts antislop as its `{}` MCP server",
                mcp::SERVER
            );
            Ok(())
        }
        [target] if target == "gemini" => gemini(&system_settings_path(), &mut io::stdout()),
        _ => Err(Error::Invalid("usage: antislop setup agy|gemini".into())),
    }
}

/// Registers the stdio MCP bridge in Agy's own MCP list: Agy has no per-launch
/// MCP option, so its list names `antislop mcp-bridge` once and each session
/// passes its gateway through the environment. It prints nothing, so that the
/// application can call it as well.
pub(in crate::lean) fn set_up_agy() -> Result<()> {
    let output = Command::new("agy")
        .args(["mcp", "add", mcp::SERVER])
        .arg(std::env::current_exe()?)
        .arg("mcp-bridge")
        .output()
        .map_err(|error| Error::Invalid(format!("cannot run agy: {error}")))?;
    let said = String::from_utf8_lossy(&output.stderr);
    let refused = format!("agy could not register antislop: {}", said.trim());
    require(output.status.success(), &refused)
}

/// Installs the settings that let Gemini reach antislop at `path`, which holds
/// for everybody on the machine. Settings that are already there are kept
/// beside it.
fn gemini(path: &Path, out: &mut dyn Write) -> Result<()> {
    let refused = |what: &str, error| {
        let path = path.display();
        Error::Invalid(format!("cannot {what} {path} (run with sudo): {error}"))
    };
    let earlier = match fs::read(path) {
        Ok(text) if text == settings_text().as_bytes() => {
            writeln!(out, "{} is already set up", path.display())?;
            return Ok(());
        }
        Ok(text) => Some(text),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => return Err(refused("read", error)),
    };
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| refused("create the directory of", error))?;
    }
    if let Some(text) = earlier {
        let kept = keep_beside(path, &text).map_err(|error| refused("back up", error))?;
        writeln!(out, "kept your earlier settings at {}", kept.display())?;
    }
    fs::write(path, settings_text()).map_err(|error| refused("write", error))?;
    say_what_changed(path, out)
}

fn say_what_changed(path: &Path, out: &mut dyn Write) -> Result<()> {
    writeln!(
        out,
        "installed Gemini system settings at {}",
        path.display()
    )?;
    writeln!(
        out,
        "every Gemini on this machine now uses only the `{}` MCP server and no longer updates itself; \
         delete that file to undo it",
        mcp::SERVER
    )?;
    Ok(())
}

/// Writes `text` to a new file next to `path` and returns where.
fn keep_beside(path: &Path, text: &[u8]) -> io::Result<PathBuf> {
    let mut number = 1;
    loop {
        let kept = PathBuf::from(format!("{}.before-antislop-{number}", path.display()));
        match fs::File::create_new(&kept) {
            Ok(mut file) => {
                file.write_all(text)?;
                file.sync_all()?;
                return Ok(kept);
            }
            Err(error) if error.kind() == ErrorKind::AlreadyExists => number += 1,
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn installed(path: &Path) -> String {
        let mut said = Vec::new();
        gemini(path, &mut said).unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), settings_text());
        String::from_utf8(said).unwrap()
    }

    #[test]
    fn earlier_gemini_settings_are_kept_beside_the_new_ones() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("gemini-cli/settings.json");
        assert!(!installed(&path).contains("kept"));
        assert!(installed(&path).contains("already set up"));

        for (number, own) in [(1, "{\"own\": 1}"), (2, "{\"own\": 2}")] {
            fs::write(&path, own).unwrap();
            let said = installed(&path);
            let kept = path.with_file_name(format!("settings.json.before-antislop-{number}"));
            assert!(said.contains(&kept.display().to_string()), "{said}");
            assert_eq!(fs::read_to_string(kept).unwrap(), own);
        }
    }

    #[test]
    fn settings_that_cannot_be_read_are_not_replaced() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        fs::create_dir(&path).unwrap();
        let error = gemini(&path, &mut Vec::new()).unwrap_err().to_string();
        assert!(error.contains("cannot read"), "{error}");
        assert!(path.is_dir());
    }
}
