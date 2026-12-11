mod display;
mod fixture;
mod foreground;

pub use display::Display;
pub use fixture::Fixture;
pub use foreground::{Foreground, Keyboard};

/// Each declaration produces one libtest registration with an exact case
/// and variant name. The shared runner supplies the same identity on failure.
macro_rules! cases {
    ($($(#[$attr:meta])* $name:ident => ($id:literal, $variant:literal, $run:expr);)+) => {
        $(
            $(#[$attr])*
            #[test]
            fn $name() {
                $crate::support::run_case($id, $variant, $run);
            }
        )+
    };
}
pub(crate) use cases;

pub fn run_case(id: &str, variant: &str, body: impl FnOnce() + std::panic::UnwindSafe) {
    eprintln!(
        "foreground case {id} [{variant}] ({})",
        std::env::consts::OS
    );
    if let Err(failure) = std::panic::catch_unwind(body) {
        eprintln!("foreground case failed: {id} [{variant}]");
        std::panic::resume_unwind(failure);
    }
}

pub fn contains_bytes(bytes: &[u8], needle: &[u8]) -> bool {
    bytes.windows(needle.len()).any(|window| window == needle)
}
