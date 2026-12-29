//! Bounded readable names for branches, checkouts and state directories.
//! Everything here is a pure function of its arguments.

/// Use the base ID if available, then try -2, -3, … until it can be reserved.
pub(in crate::lean) fn unique_id(base: &str, mut reserve: impl FnMut(&str) -> bool) -> String {
    let mut id = base.to_owned();
    let mut suffix = 2;
    while !reserve(&id) {
        id = format!("{base}-{suffix}");
        suffix += 1;
    }
    id
}

/// Longest name in bytes, without the fixed `antislop/` branch prefix.
pub const MAX: usize = 64;
/// Longest readable part of a compact name in bytes.
pub const LABEL: usize = 24;
/// Digest widths in hex digits, widened only when a shorter one collides.
/// Never 32: that is an undashed UUID.
pub const WIDTHS: [usize; 4] = [12, 16, 20, 24];

/// `<label>-<digest prefix>`. `digest` turns `identity` into hex; it is passed
/// in so that callers can force collisions in tests. A label that says nothing
/// (empty or a UUID) or that would read as a `combine-` checkout is `task`.
pub fn compact(
    label: &str,
    identity: &str,
    digest: impl Fn(&str) -> String,
    width: usize,
) -> String {
    let label = readable_label(label)
        .filter(|label| !label.starts_with("combine-"))
        .unwrap_or("task");
    format!("{label}-{}", compact_digest(identity, digest, width))
}

/// The unlabelled form, for plan and session records.
pub fn compact_digest(identity: &str, digest: impl Fn(&str) -> String, width: usize) -> String {
    let mut digest = digest(identity);
    digest.truncate(width.min(WIDTHS[WIDTHS.len() - 1]));
    digest
}

/// Within the length bound and free of full UUIDs and 64-hex digests.
pub fn is_compact(name: &str) -> bool {
    // An undashed UUID is 32 hex digits, so this also excludes longer digests.
    let undashed = name
        .split(|c: char| !c.is_ascii_hexdigit())
        .any(|run| run.len() >= 32);
    name.len() <= MAX && !undashed && !contains_groups(name, &[8, 4, 4, 4, 12])
}

/// The form of a full digest, which earlier versions put into names.
pub fn is_sha256_hex(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub fn fit_branch(branch: &str, suffix: &str) -> String {
    let (kind, slug) = branch
        .split_once('/')
        .map_or((String::new(), branch), |(kind, slug)| {
            (format!("{kind}/"), slug)
        });
    let mut slug = &slug[..slug.floor_char_boundary(MAX)];
    slug = &slug[..identifier_start(slug).unwrap_or(slug.len())];
    loop {
        let trimmed = slug.trim_end_matches(['-', '/', '.']);
        let readable = if trimmed.is_empty() {
            "session"
        } else {
            trimmed
        };
        let name = format!("{kind}{readable}{suffix}");
        if trimmed.is_empty() || is_compact(&name) {
            return name;
        }
        slug = &trimmed[..trimmed.floor_char_boundary(trimmed.len() - 1)];
    }
}

fn identifier_start(text: &str) -> Option<usize> {
    (0..text.len()).find(|&start| {
        let digest = text.as_bytes()[start..]
            .get(..32)
            .is_some_and(|run| run.iter().all(u8::is_ascii_hexdigit));
        digest
            || text
                .get(start..start + 36)
                .is_some_and(|run| contains_groups(run, &[8, 4, 4, 4, 12]))
    })
}

/// `text` cut to [`LABEL`] bytes without a trailing `-`, or none when nothing
/// readable is left: it is empty or a (cut) UUID or digest.
pub(super) fn readable_label(text: &str) -> Option<&str> {
    let label = text[..text.floor_char_boundary(LABEL)].trim_end_matches('-');
    let digest = label.len() == LABEL && label.bytes().all(|b| b.is_ascii_hexdigit());
    // The first four groups of a UUID would be completed by a digest suffix.
    (!label.is_empty() && !digest && !contains_groups(label, &[8, 4, 4, 4])).then_some(label)
}

/// Whether hex groups of these lengths, joined by `-`, occur anywhere.
fn contains_groups(text: &str, groups: &[usize]) -> bool {
    let length = groups.iter().sum::<usize>() + groups.len() - 1;
    text.as_bytes().windows(length).any(|window| {
        let mut parts = window.split(|byte| *byte == b'-');
        groups.iter().all(|group| {
            parts
                .next()
                .is_some_and(|part| part.len() == *group && part.iter().all(u8::is_ascii_hexdigit))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const UUID: &str = "a8b470d0-ae3e-4833-a510-4b809fffd09a";

    fn sha(identity: &str) -> String {
        crate::hash(identity)
    }

    #[test]
    fn every_label_and_width_gives_a_stable_compact_name() {
        let undashed = UUID.replace('-', "");
        let labels = [
            "fix-login".to_owned(),
            "name-rules-and-stable-project-directory-lookup".repeat(4),
            "é".repeat(40),
            UUID.to_owned(),
            UUID.to_uppercase(),
            format!("x{UUID}"),
            format!("fix-{UUID}"),
            undashed,
            sha("label"),
            "combine-results".to_owned(),
            String::new(),
            "---".to_owned(),
        ];
        for label in &labels {
            for width in WIDTHS {
                let name = compact(label, "plan/t1", sha, width);
                assert_eq!(name, compact(label, "plan/t1", sha, width));
                assert!(is_compact(&name), "{name}");
                assert!(is_compact(&format!("combine-{name}")), "{name}");
                assert!(name.len() <= LABEL + 1 + 24, "{name}");
                assert!(!name.starts_with("combine-"), "{name}");
                assert!(name.ends_with(&format!("-{}", &sha("plan/t1")[..width])));
            }
        }
        let digest = &sha("plan/t1")[..12];
        for (label, expected) in [
            ("fix-login", "fix-login"),
            ("name-rules-and-stable-p-roject", "name-rules-and-stable-p"),
            (UUID, "task"),
            ("combine-results", "task"),
            ("combined-results", "combined-results"),
            ("", "task"),
        ] {
            assert_eq!(
                compact(label, "plan/t1", sha, 12),
                format!("{expected}-{digest}")
            );
        }
    }

    #[test]
    fn a_wider_digest_separates_colliding_identities() {
        let colliding = |identity: &str| format!("{}{}", "a".repeat(12), sha(identity));
        let name = |identity, width| compact("same", identity, colliding, width);
        assert_eq!(name("one", 12), name("two", 12));
        assert_ne!(name("one", 16), name("two", 16));
    }

    #[test]
    fn unlabelled_names_are_only_the_digest_and_never_a_uuid() {
        for width in WIDTHS {
            assert_eq!(compact_digest("plan", sha, width), sha("plan")[..width]);
        }
        assert_eq!(compact_digest("plan", sha, 32).len(), 24);
    }

    #[test]
    fn full_identities_and_long_names_are_not_compact() {
        assert!(is_compact(&"x".repeat(MAX)));
        assert!(!is_compact(&"x".repeat(MAX + 1)));
        assert!(!is_compact(UUID));
        assert!(!is_compact(&format!("task-{UUID}")));
        assert!(!is_compact(&UUID.replace('-', "")));
        assert!(!is_compact(&sha("identity")));
        assert!(is_compact("a8b470d0-ae3e-4833-a510"));
    }
}
