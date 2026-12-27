use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

pub(crate) struct ShellGroup(pub(crate) Child);

impl ShellGroup {
    pub(crate) fn start(directory: &Path, name: &str, on_term: &str) -> Self {
        let ready = directory.join(name);
        let script = format!("trap '{on_term}' TERM; : > \"$0\"; while :; do sleep 0.1; done");
        let child = Command::new("sh")
            .args(["-c", &script])
            .arg(&ready)
            .process_group(0)
            .spawn()
            .unwrap();
        let group = Self(child);
        let deadline = Instant::now() + Duration::from_secs(30);
        while !ready.exists() {
            assert!(Instant::now() < deadline, "the shell did not start");
            std::thread::sleep(Duration::from_millis(10));
        }
        group
    }
}

impl Drop for ShellGroup {
    fn drop(&mut self) {
        // SAFETY: signals only the group started above.
        unsafe { libc::kill(-(self.0.id() as i32), libc::SIGKILL) };
        let _ = self.0.wait();
    }
}
