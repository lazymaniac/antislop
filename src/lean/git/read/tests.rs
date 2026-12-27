use super::{Blobs, blob_texts, ok};
use std::fs;
use std::path::Path;
use tempfile::TempDir;

const ABSENT: &str = "0123456789012345678901234567890123456789";

fn repository() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    ok(dir.path(), &["init", "--quiet"]).unwrap();
    dir
}

/// The id of `content`, stored byte for byte.
fn stored(dir: &Path, content: &[u8]) -> String {
    fs::write(dir.join("content"), content).unwrap();
    ok(dir, &["hash-object", "-w", "--no-filters", "content"]).unwrap()
}

/// Whether the child `pid` of this process has ended and been waited for.
fn reaped(pid: u32) -> bool {
    let mut status = 0;
    // SAFETY: `status` is writable and `WNOHANG` returns at once.
    let found = unsafe { libc::waitpid(pid.cast_signed(), &mut status, libc::WNOHANG) };
    let error = std::io::Error::last_os_error().raw_os_error();
    found == -1 && error == Some(libc::ECHILD)
}

#[test]
fn each_content_is_read_whole_and_a_binary_one_dropped() {
    let dir = repository();
    let large = "a line of a large file\n".repeat(250_000);
    let cases: [(&[u8], Option<&str>); 6] = [
        (b"one\ntwo\n", Some("one\ntwo\n")),
        ("Übung 🚀\r\nno end".as_bytes(), Some("Übung 🚀\r\nno end")),
        (b"a \xff b\n", Some("a \u{fffd} b\n")),
        (b"", Some("")),
        (b"a\0b\n", None),
        (large.as_bytes(), Some(&large)),
    ];
    let mut blobs = Blobs::open(dir.path()).unwrap();
    for (content, expected) in cases {
        let id = stored(dir.path(), content);
        assert_eq!(blobs.text(&id).unwrap().as_deref(), expected);
    }
    blobs.close().unwrap();
}

#[test]
fn more_ids_than_a_pipe_holds_come_back_in_the_order_asked() {
    let dir = repository();
    let one = stored(dir.path(), b"one\n");
    let two = stored(dir.path(), b"two\n");
    let ids = [one.as_str(), two.as_str()].repeat(2_000);
    let texts = blob_texts(dir.path(), &ids).unwrap();
    let expected = [Some("one\n".to_owned()), Some("two\n".to_owned())];
    assert!(texts.iter().eq(expected.iter().cycle().take(4_000)));
}

#[test]
fn a_missing_object_is_named() {
    let dir = repository();
    let present = stored(dir.path(), b"one\n");
    let error = blob_texts(dir.path(), &[&present, ABSENT]).unwrap_err();
    let expected = format!("git cat-file: cannot read {ABSENT}");
    assert_eq!(error.to_string(), expected);
}

#[test]
fn a_failing_git_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let nowhere = dir.path().join("absent");
    for ids in [&[ABSENT][..], &[]] {
        let error = blob_texts(&nowhere, ids).unwrap_err();
        assert_eq!(error.to_string(), "git cat-file failed");
    }
}

#[test]
fn stopping_after_the_first_file_leaves_no_git_behind() {
    let dir = repository();
    let id = stored(dir.path(), &vec![b'a'; 4 << 20]);
    let mut blobs = Blobs::open(dir.path()).unwrap();
    assert!(blobs.text(&id).unwrap().is_some());
    let git = blobs.git.id();
    drop(blobs);
    assert!(reaped(git));
}
