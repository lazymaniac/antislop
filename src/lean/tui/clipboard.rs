//! Clipboard access for text output and image input.
pub fn read_image() -> std::result::Result<Vec<u8>, String> {
    #[cfg(target_os = "macos")]
    {
        read_macos_image()
    }
    #[cfg(not(target_os = "macos"))]
    {
        read_other_clipboard_image()
    }
}

#[cfg(target_os = "macos")]
fn read_macos_image() -> std::result::Result<Vec<u8>, String> {
    const SCRIPT: &str = "ObjC.import('AppKit'); var pasteboard = $.NSPasteboard.generalPasteboard; var data = pasteboard.dataForType('public.png'); if (!data) data = pasteboard.dataForType('public.jpeg'); if (!data) data = pasteboard.dataForType('public.tiff'); if (!data) throw new Error('clipboard does not expose a PNG, JPEG, or TIFF image'); $.NSFileHandle.fileHandleWithStandardOutput.writeData(data);";
    let output = std::process::Command::new("osascript")
        .args(["-l", "JavaScript", "-e", SCRIPT])
        .output()
        .map_err(|error| format!("clipboard image access requires osascript: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "osascript could not read a clipboard image: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    validate_clipboard_image(output.stdout)
}

#[cfg(not(target_os = "macos"))]
fn read_other_clipboard_image() -> std::result::Result<Vec<u8>, String> {
    #[cfg(target_os = "linux")]
    let candidates: &[(&str, &[&str])] = &[
        ("wl-paste", &["--type", "image/png"]),
        ("wl-paste", &["--type", "image/jpeg"]),
        ("wl-paste", &["--type", "image/gif"]),
        ("wl-paste", &["--type", "image/webp"]),
        (
            "xclip",
            &["-selection", "clipboard", "-t", "image/png", "-o"],
        ),
        (
            "xclip",
            &["-selection", "clipboard", "-t", "image/jpeg", "-o"],
        ),
        (
            "xclip",
            &["-selection", "clipboard", "-t", "image/gif", "-o"],
        ),
        (
            "xclip",
            &["-selection", "clipboard", "-t", "image/webp", "-o"],
        ),
    ];
    #[cfg(not(target_os = "linux"))]
    let candidates: &[(&str, &[&str])] = &[];
    let mut failures = Vec::new();
    for (program, args) in candidates {
        match std::process::Command::new(program).args(*args).output() {
            Ok(output) if output.status.success() => {
                match validate_clipboard_image(output.stdout) {
                    Ok(bytes) => return Ok(bytes),
                    Err(error) => failures.push(format!("{program}: {error}")),
                }
            }
            Ok(output) => failures.push(format!(
                "{program} exited {}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            )),
            Err(error) => failures.push(format!("{program}: {error}")),
        }
    }
    if failures.is_empty() {
        Err("clipboard image paste is unsupported on this platform".into())
    } else {
        Err(format!(
            "clipboard image unavailable ({}); use a dropped image file instead",
            failures.join("; ")
        ))
    }
}

fn validate_clipboard_image(bytes: Vec<u8>) -> std::result::Result<Vec<u8>, String> {
    if bytes.len() > crate::lean::content::MAX_IMAGE_BYTES {
        return Err("clipboard image exceeds the 20 MiB limit".into());
    }
    crate::lean::content::image_type(&bytes)
        .map(|_| bytes)
        .map_err(|error| format!("invalid clipboard image data: {error}"))
}

use super::sanitize::sanitize;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::io::{self, Write};

/// Bound terminal control-string size as well as native fallback input.
pub const MAX_CLIPBOARD_BYTES: usize = 64 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum CopyMethod {
    Osc52,
    Fallback { osc52_error: String },
}

pub fn clipboard_sequence(text: &str) -> String {
    format!("\x1b]52;c;{}\x07", STANDARD.encode(sanitize(text)))
}

/// A successful write is the strongest acknowledgement OSC 52 provides.
/// Terminals that silently ignore OSC 52 cannot be detected this way.
fn copy_with_fallback(
    writer: &mut impl Write,
    text: &str,
    fallback: impl FnOnce(&str) -> io::Result<()>,
) -> io::Result<CopyMethod> {
    validate_size(text.len(), "selection exceeds the 64 KiB clipboard limit")?;
    let clean = sanitize(text);
    validate_size(
        clean.len(),
        "sanitized selection exceeds the 64 KiB clipboard limit",
    )?;
    match write_osc52(writer, &clean) {
        Ok(()) => Ok(CopyMethod::Osc52),
        Err(primary) => {
            fallback(&clean).map_err(|secondary| {
                io::Error::other(format!(
                    "OSC 52 failed: {primary}; clipboard fallback failed: {secondary}"
                ))
            })?;
            Ok(CopyMethod::Fallback {
                osc52_error: primary.to_string(),
            })
        }
    }
}

fn validate_size(size: usize, message: &str) -> io::Result<()> {
    if size > MAX_CLIPBOARD_BYTES {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, message));
    }
    Ok(())
}

/// Dedicated environment gate for the e2e suites: when it is set at launch,
/// the OSC 52 primary write fails exactly once per process before any byte
/// reaches the terminal, so the real native fallback (fixture `pbcopy` on
/// macOS, the platform diagnostic elsewhere) can be observed on the ordinary
/// Ctrl+Y path. Ordinary builds never set it and stay byte-identical.
const OSC52_FAULT_ENV: &str = "ANTISLOP_E2E_OSC52_FAIL_ONCE";
static OSC52_FAULT_SPENT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn osc52_fault_injected(armed: bool) -> bool {
    armed && !OSC52_FAULT_SPENT.swap(true, std::sync::atomic::Ordering::SeqCst)
}

fn write_osc52(writer: &mut impl Write, text: &str) -> io::Result<()> {
    write_osc52_with_fault(
        writer,
        text,
        std::env::var_os(OSC52_FAULT_ENV).is_some_and(|value| value != "0"),
    )
}

fn write_osc52_with_fault(writer: &mut impl Write, text: &str, armed: bool) -> io::Result<()> {
    if osc52_fault_injected(armed) {
        return Err(io::Error::other(
            "OSC 52 write failed (e2e fault injection)",
        ));
    }
    writer.write_all(clipboard_sequence(text).as_bytes())?;
    writer.flush()
}

pub fn copy_text(writer: &mut impl Write, text: &str) -> io::Result<CopyMethod> {
    copy_with_fallback(writer, text, native_copy)
}

#[cfg(not(target_os = "macos"))]
fn native_copy(_: &str) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "pbcopy is available only on macOS",
    ))
}

#[cfg(target_os = "macos")]
fn native_copy(text: &str) -> io::Result<()> {
    use std::process::{Command, Stdio};
    let mut child = Command::new("pbcopy")
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let writer = feed_stdin(child.stdin.take(), text.to_owned());
    let errors = drain_stderr(child.stderr.take());
    let status = wait_for_exit(&mut child);
    if status.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    finish_copy(writer, errors, status)
}

#[cfg(target_os = "macos")]
fn feed_stdin(
    input: Option<std::process::ChildStdin>,
    text: String,
) -> std::thread::JoinHandle<io::Result<()>> {
    std::thread::spawn(move || {
        input
            .ok_or_else(|| io::Error::other("pbcopy stdin unavailable"))?
            .write_all(text.as_bytes())
    })
}

#[cfg(target_os = "macos")]
fn drain_stderr(
    stderr: Option<std::process::ChildStderr>,
) -> std::thread::JoinHandle<io::Result<String>> {
    std::thread::spawn(move || read_diagnostic(stderr))
}

#[cfg(target_os = "macos")]
fn read_diagnostic(stderr: Option<std::process::ChildStderr>) -> io::Result<String> {
    use std::io::Read;
    let mut diagnostic = Vec::new();
    if let Some(mut stderr) = stderr {
        let mut chunk = [0; 1024];
        loop {
            let count = stderr.read(&mut chunk)?;
            if count == 0 {
                break;
            }
            diagnostic.extend_from_slice(&chunk[..count.min(4096 - diagnostic.len())]);
        }
    }
    Ok(String::from_utf8_lossy(&diagnostic).into_owned())
}

#[cfg(target_os = "macos")]
fn wait_for_exit(child: &mut std::process::Child) -> io::Result<std::process::ExitStatus> {
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "pbcopy timed out"));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(target_os = "macos")]
fn finish_copy(
    writer: std::thread::JoinHandle<io::Result<()>>,
    errors: std::thread::JoinHandle<io::Result<String>>,
    status: io::Result<std::process::ExitStatus>,
) -> io::Result<()> {
    let written = writer
        .join()
        .map_err(|_| io::Error::other("pbcopy stdin writer panicked"))?;
    let diagnostic = errors
        .join()
        .map_err(|_| io::Error::other("pbcopy stderr reader panicked"))??;
    let status = status?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "pbcopy: {status}: {}",
            sanitize(&diagnostic)
        )));
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_copy_writes_nothing_and_does_not_run_fallback() {
        let mut output = Vec::new();
        assert!(
            copy_with_fallback(&mut output, &"x".repeat(MAX_CLIPBOARD_BYTES + 1), |_| {
                panic!("oversized clipboard input must not reach pbcopy")
            })
            .is_err()
        );
        assert!(output.is_empty());
        copy_with_fallback(&mut output, &"x".repeat(MAX_CLIPBOARD_BYTES), |_| {
            panic!("successful OSC 52 must not reach pbcopy")
        })
        .unwrap();
        assert!(output.len() < 90_000);
    }

    #[test]
    fn expanded_tabs_cannot_exceed_clipboard_limit() {
        let mut output = Vec::new();
        let error = copy_with_fallback(&mut output, &"\t".repeat(MAX_CLIPBOARD_BYTES), |_| {
            panic!("oversized sanitized text must not reach fallback")
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert!(output.is_empty());
    }

    struct BrokenWriter {
        fail_flush: bool,
    }
    impl Write for BrokenWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.fail_flush {
                Ok(bytes.len())
            } else {
                Err(io::Error::other("write failure"))
            }
        }
        fn flush(&mut self) -> io::Result<()> {
            Err(io::Error::other("flush failure"))
        }
    }

    #[test]
    fn success_never_runs_fallback() {
        let mut output = Vec::new();
        let method =
            copy_with_fallback(&mut output, "foo", |_| panic!("fallback after success")).unwrap();
        assert_eq!(method, CopyMethod::Osc52);
        assert_eq!(output, b"\x1b]52;c;Zm9v\x07");
    }

    #[test]
    fn write_and_flush_errors_use_sanitized_fallback_and_keep_primary_error() {
        for fail_flush in [false, true] {
            let method = copy_with_fallback(
                &mut BrokenWriter { fail_flush },
                "\x1b[31mfoo\x1b[0m",
                |text| {
                    assert_eq!(text, "foo");
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(
                method,
                CopyMethod::Fallback {
                    osc52_error: if fail_flush {
                        "flush failure"
                    } else {
                        "write failure"
                    }
                    .into()
                }
            );
        }
    }

    #[test]
    fn both_failures_reach_the_caller() {
        let error = copy_with_fallback(&mut BrokenWriter { fail_flush: false }, "foo", |_| {
            Err(io::Error::other("pbcopy unavailable"))
        })
        .unwrap_err();
        assert!(error.to_string().contains("write failure"));
        assert!(error.to_string().contains("pbcopy unavailable"));
    }
    #[test]
    fn fault_injection_is_one_shot_per_process() {
        let mut sink = Vec::new();
        let error = write_osc52_with_fault(&mut sink, "x", true).unwrap_err();
        assert!(error.to_string().contains("e2e fault injection"));
        assert!(
            sink.is_empty(),
            "the injected fault must precede any output"
        );
        // Disarmed writers never observe the fault, and a second armed writer
        // in the same process falls through to the ordinary write.
        write_osc52_with_fault(&mut sink, "y", false).unwrap();
        write_osc52_with_fault(&mut sink, "z", true).unwrap();
        assert_eq!(
            String::from_utf8(sink).unwrap(),
            "\x1b]52;c;eQ==\x07\x1b]52;c;eg==\x07"
        );
    }

    #[test]
    fn osc52_padding_and_sanitization() {
        for (text, encoded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("\x1b]52;c;evil\x07foo", "Zm9v"),
        ] {
            assert_eq!(clipboard_sequence(text), format!("\x1b]52;c;{encoded}\x07"));
        }
    }
}
