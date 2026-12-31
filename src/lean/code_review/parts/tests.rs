use super::*;
use crate::config::CodeReviewUse;
use crate::lean::code_review::{Reviewed, Scope, inventory};
use crate::lean::tasks::work_kind_name;
use std::collections::{BTreeSet, HashMap};

/// Every work kind reviewed by a profile of its own, named after the kind.
fn profile_per_kind() -> Config {
    let mut config = Config::example();
    let shared = config.profiles["agent"].clone();
    for kind in WorkKind::ALL {
        let name = format!("{kind:?}");
        config.profiles.insert(name.clone(), shared.clone());
        config
            .routing
            .entry(work_kind_name(kind).into())
            .or_default()
            .reviewer = Some(name);
    }
    config
}

fn file(path: &str, line_bytes: &[usize]) -> ScopeFile {
    ScopeFile {
        path: path.into(),
        bytes: line_bytes.iter().sum::<usize>() as u64,
        lines: line_bytes.len(),
        line_bytes: line_bytes.to_vec(),
    }
}

fn check(id: &str, source: Source, enabled: bool) -> Check {
    Check {
        id: id.into(),
        source,
        text: "Look".into(),
        enabled,
        used: CodeReviewUse::All,
    }
}

fn checks_of(config: &Config, files: &[ScopeFile]) -> Vec<Check> {
    inventory(config, Reviewed::new(&Scope::Project, files))
}

fn judged(checks: &[Check]) -> Vec<&str> {
    let judged = checks
        .iter()
        .filter(|check| check.enabled && judging_kind(check.source).is_some());
    judged.map(|check| check.id.as_str()).collect()
}

/// The judged checks that judge a file like this one.
fn fitting<'a>(checks: &'a [Check], path: &str) -> Vec<&'a str> {
    let documents = path.ends_with(".md");
    let fitting = checks.iter().filter(|check| {
        let judged = check.enabled && judging_kind(check.source).is_some();
        judged && check.used.concerns(documents)
    });
    fitting.map(|check| check.id.as_str()).collect()
}

fn ranges(part: &Part) -> Vec<(&str, usize, usize)> {
    let files = part.files.iter();
    files
        .map(|file| (file.path.as_str(), file.first_line, file.last_line))
        .collect()
}

/// The check ids of each lane.
fn lists(lanes: &[Lane]) -> Vec<Vec<&str>> {
    lanes.iter().map(|lane| ids(&lane.parts[0])).collect()
}

fn ids(part: &Part) -> Vec<&str> {
    part.checks.iter().map(String::as_str).collect()
}

fn part_bytes(part: &Part, files: &[ScopeFile]) -> usize {
    let bytes = |range: &PartFile| {
        let file = files.iter().find(|file| file.path == range.path).unwrap();
        file.line_bytes[range.first_line - 1..range.last_line]
            .iter()
            .sum::<usize>()
    };
    part.files.iter().map(bytes).sum()
}

fn assert_within_limits(lanes: &[Lane], files: &[ScopeFile]) {
    for part in lanes.iter().flat_map(|lane| &lane.parts) {
        assert!(!part.checks.is_empty() && part.checks.len() <= PART_CHECKS);
        assert!(!part.files.is_empty() && part.candidates.is_empty());
        let single_line =
            part.files.len() == 1 && part.files[0].first_line == part.files[0].last_line;
        let bytes = part_bytes(part, files);
        assert!(bytes <= PART_BYTES || single_line, "{bytes} {part:?}");
    }
}

/// How often each pair of file line and check is in a part.
fn pairs(lanes: &[Lane]) -> HashMap<(&str, usize, &str), usize> {
    let mut pairs = HashMap::new();
    for part in lanes.iter().flat_map(|lane| &lane.parts) {
        let lines = part.files.iter().flat_map(|file| {
            (file.first_line..=file.last_line).map(|line| (file.path.as_str(), line))
        });
        for (path, line) in lines {
            for check in &part.checks {
                *pairs.entry((path, line, check.as_str())).or_default() += 1;
            }
        }
    }
    pairs
}

fn assert_covers_once(lanes: &[Lane], checks: &[Check], files: &[ScopeFile]) {
    let pairs = pairs(lanes);
    let mut expected = 0;
    for file in files {
        let fitting = fitting(checks, &file.path);
        expected += file.lines * fitting.len();
        for (line, check) in
            (1..=file.lines).flat_map(|line| fitting.iter().map(move |check| (line, *check)))
        {
            assert_eq!(pairs.get(&(file.path.as_str(), line, check)), Some(&1));
        }
    }
    assert_eq!(pairs.len(), expected);
}

/// A repeatable stream of numbers below the asked bound.
struct Random(u64);

impl Random {
    fn below(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % bound as u64) as usize
    }

    fn line(&mut self) -> usize {
        match self.below(12) {
            0 => PART_BYTES + 1 + self.below(PART_BYTES),
            1 => PART_BYTES,
            2..=5 => 1 + self.below(30_000),
            _ => 1 + self.below(200),
        }
    }

    fn files(&mut self) -> Vec<ScopeFile> {
        const DIRECTORIES: [&str; 4] = ["", "src/", "src/a/", "docs/"];
        let count = 1 + self.below(8);
        let mut file_of = |index| {
            let ending = ["rs", "rs", "toml", "md"][self.below(4)];
            let path = format!("{}f{index}.{ending}", DIRECTORIES[self.below(4)]);
            let lines: Vec<usize> = (0..self.below(12)).map(|_| self.line()).collect();
            file(&path, &lines)
        };
        (0..count).map(&mut file_of).collect()
    }

    /// Blocks of one source each, some longer than a part takes.
    fn checks(&mut self) -> Vec<Check> {
        const USES: [CodeReviewUse; 5] = [
            CodeReviewUse::All,
            CodeReviewUse::Code,
            CodeReviewUse::Change,
            CodeReviewUse::Documents,
            CodeReviewUse::Never,
        ];
        let mut checks = Vec::new();
        for block in 0..1 + self.below(7) {
            let kind = WorkKind::ALL[self.below(WorkKind::ALL.len() - 1)];
            let sources = [
                Source::Risk(kind),
                Source::Risk(kind),
                Source::Hygiene,
                Source::Size,
                Source::Command,
                Source::Gate(kind),
            ];
            let source = sources[self.below(sources.len())];
            for index in 0..self.below(45) {
                let id = format!("{block}-{index}");
                checks.push(Check {
                    used: USES[self.below(USES.len())],
                    ..check(&id, source, self.below(8) != 0)
                });
            }
        }
        checks
    }
}

#[test]
fn generated_reviews_put_every_line_and_check_in_exactly_one_part() {
    let configs = [Config::example(), profile_per_kind()];
    for seed in 1..=150 {
        let mut random = Random(seed * 2_654_435_761);
        let (files, checks) = (random.files(), random.checks());
        let lanes = lanes(&configs[seed as usize % 2], &checks, &files).unwrap();
        let judged = |file: &ScopeFile| file.lines > 0 && !fitting(&checks, &file.path).is_empty();
        assert_eq!(lanes.is_empty(), !files.iter().any(judged));
        if !lanes.is_empty() {
            assert_covers_once(&lanes, &checks, &files);
            assert_within_limits(&lanes, &files);
        }
    }
}

#[test]
fn one_profile_gets_whole_work_kinds_in_as_few_lanes_as_possible() {
    let config = Config::example();
    let files = [file("a.rs", &[10])];
    let checks = checks_of(&config, &files);
    let lanes = lanes(&config, &checks, &files).unwrap();
    let lists = lists(&lanes);

    assert_eq!(judged(&checks).len(), 64);
    let place = |id: &&str| checks.iter().position(|check| check.id == **id);
    assert!(lists.iter().all(|list| list.is_sorted_by_key(place)));
    let mut listed = lists.concat();
    listed.sort_by_key(place);
    assert_eq!(listed, judged(&checks));
    assert_eq!(lists.len(), listed.len().div_ceil(PART_CHECKS));
    assert!(lanes.iter().all(|lane| lane.reviewer.profile == "agent"));
    for source in checks.iter().map(|check| check.source) {
        let of_source: Vec<&str> = checks
            .iter()
            .filter(|check| check.source == source && check.enabled)
            .map(|check| check.id.as_str())
            .collect();
        let holding = |list: &&Vec<&str>| list.iter().any(|id| of_source.contains(id));
        let lanes_of_source = lists.iter().filter(holding).count();
        assert!(
            judging_kind(source).is_none() || lanes_of_source <= 1,
            "{source:?}"
        );
    }
}

#[test]
fn a_profile_per_work_kind_gives_a_lane_per_kind_with_hygiene_on_code_quality() {
    let config = profile_per_kind();
    let files = [file("a.rs", &[10])];
    let checks = checks_of(&config, &files);
    let lanes = lanes(&config, &checks, &files).unwrap();

    let mut profiles = BTreeSet::new();
    for (lane, ids) in lanes.iter().zip(lists(&lanes)) {
        let profile = lane.reviewer.profile.as_str();
        assert!(profiles.insert(profile), "one lane for {profile}");
        let expected: Vec<&str> = checks
            .iter()
            .filter(|check| check.enabled)
            .filter(|check| {
                judging_kind(check.source).is_some_and(|kind| format!("{kind:?}") == profile)
            })
            .map(|check| check.id.as_str())
            .collect();
        assert_eq!(ids, expected);
    }
    let judging = [
        "Architecture",
        "CodeQuality",
        "Delivery",
        "Implementation",
        "SecurityPerformance",
        "Testing",
    ];
    assert_eq!(profiles, BTreeSet::from(judging));
    let quality = lanes
        .iter()
        .position(|lane| lane.reviewer.profile == "CodeQuality")
        .unwrap();
    assert!(lists(&lanes)[quality].contains(&"H006"));
}

#[test]
fn documents_and_other_files_get_the_checks_that_fit_them() {
    let config = Config::example();
    let files = [
        file("docs/guide.md", &[10]),
        file("docs/make.py", &[10]),
        file("README.md", &[10]),
    ];
    let checks = checks_of(&config, &files);
    let lanes = lanes(&config, &checks, &files).unwrap();

    let (documents, code): (Vec<_>, Vec<_>) = lanes
        .iter()
        .partition(|lane| ranges(&lane.parts[0])[0].0.ends_with(".md"));
    let ids_of = |lanes: &[&Lane]| -> BTreeSet<String> {
        let parts = lanes.iter().flat_map(|lane| &lane.parts);
        parts.flat_map(|part| part.checks.clone()).collect()
    };
    let (documents, code) = (ids_of(&documents), ids_of(&code));
    let expected = ["H011", "R088", "R089", "R090", "R200", "R260", "R263"];
    assert_eq!(documents, BTreeSet::from(expected.map(str::to_owned)));
    assert!(code.contains("H003") && !code.contains("R089"), "{code:?}");
    assert!(code.contains("R260") && !code.contains("R200"), "{code:?}");
    assert_covers_once(&lanes, &checks, &files);
}

#[test]
fn a_work_kind_over_the_limit_is_split_and_switched_off_checks_are_left_out() {
    let source = Source::Risk(WorkKind::Testing);
    let checks: Vec<Check> = (0..70)
        .map(|index| check(&format!("R{index}"), source, index % 7 != 0))
        .collect();
    let lanes = lanes(&Config::example(), &checks, &[file("a.rs", &[10])]).unwrap();

    let sizes: Vec<usize> = lists(&lanes).iter().map(Vec::len).collect();
    assert_eq!(sizes, [30, 30]);
    assert_eq!(lists(&lanes).concat(), judged(&checks));
}

#[test]
fn a_file_over_the_limit_is_split_at_line_borders_and_a_long_line_stands_alone() {
    let checks = [check("H001", Source::Hygiene, true)];
    let large = file("big.rs", &[1024; 150]);
    let long = file("long.js", &[10, 3 * PART_BYTES, 10]);
    let lanes = lanes(&Config::example(), &checks, &[large, long]).unwrap();

    let parts: Vec<_> = lanes[0].parts.iter().map(ranges).collect();
    assert_eq!(
        parts,
        [
            vec![("big.rs", 1, 64)],
            vec![("big.rs", 65, 128)],
            vec![("big.rs", 129, 150), ("long.js", 1, 1)],
            vec![("long.js", 2, 2)],
            vec![("long.js", 3, 3)],
        ]
    );
}

#[test]
fn files_of_one_directory_stay_together_in_any_input_order() {
    let checks = [check("H001", Source::Hygiene, true)];
    let size = [PART_BYTES * 2 / 5];
    let mut files =
        ["a/x.rs", "b.rs", "b/one.rs", "b/two.rs", "b/sub/deep.rs"].map(|path| file(path, &size));
    let expected = lanes(&Config::example(), &checks, &files).unwrap();
    files.reverse();

    assert_eq!(
        lanes(&Config::example(), &checks, &files).unwrap(),
        expected
    );
    let paths: Vec<Vec<&str>> = expected[0]
        .parts
        .iter()
        .map(|part| part.files.iter().map(|file| file.path.as_str()).collect())
        .collect();
    assert_eq!(
        paths,
        [
            vec!["b.rs", "a/x.rs"],
            vec!["b/one.rs", "b/two.rs"],
            vec!["b/sub/deep.rs"]
        ]
    );
}

#[test]
fn unicode_lines_count_in_bytes_and_repeated_calls_agree() {
    let line = format!("{}\n", "ß€🦀".repeat(1000));
    let text = line.repeat(10);
    let files = [ScopeFile::new("übung ç/é.md", text.len() as u64, &text)];
    let config = Config::example();
    let checks = checks_of(&config, &files);
    let first = lanes(&config, &checks, &files).unwrap();

    assert_eq!(files[0].line_bytes, [line.len(); 10]);
    let parts: Vec<_> = first[0].parts.iter().map(ranges).collect();
    assert_eq!(
        parts,
        [vec![("übung ç/é.md", 1, 7)], vec![("übung ç/é.md", 8, 10)]]
    );
    assert_covers_once(&first, &checks, &files);
    assert_eq!(lanes(&config, &checks, &files).unwrap(), first);
}

#[test]
fn without_a_judged_check_or_a_line_there_is_no_lane() {
    let config = Config::example();
    let checks = checks_of(&config, &[]);
    let unjudged = [
        check("R001", Source::Risk(WorkKind::Testing), false),
        check("size:nesting", Source::Size, true),
        check("cmd:1", Source::Command, true),
        check("gate:audit", Source::Gate(WorkKind::Testing), true),
    ];
    let some = [file("a.rs", &[10])];

    assert!(lanes(&config, &[], &some).unwrap().is_empty());
    assert!(lanes(&config, &unjudged, &some).unwrap().is_empty());
    assert!(lanes(&config, &checks, &[]).unwrap().is_empty());
    assert!(
        lanes(&config, &checks, &[file("empty.rs", &[])])
            .unwrap()
            .is_empty()
    );
}
