mod display;
mod fixture;
mod foreground;
pub mod helpers;
mod multi_project;
pub mod providers;

pub use display::Display;
pub use fixture::{Fixture, FixtureOptions};
pub use foreground::{Foreground, Keyboard};
pub use multi_project::MultiProjectFixture;

/// Each declaration produces one libtest registration with an exact case
/// and variant name. The shared runner supplies the same identity on failure.
macro_rules! cases {
    ($($(#[$attr:meta])* $name:ident => ($id:literal, $variant:literal, $run:expr);)+) => {
        #[allow(dead_code)]
        pub(crate) const REGISTERED_IDS: &[&str] = &[$($id),+];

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
