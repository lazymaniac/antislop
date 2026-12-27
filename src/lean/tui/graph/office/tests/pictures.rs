//! The pictures: rooms, people and things, and the colors with a meaning.

use super::pixmap::Rgb;
use super::props::{Board, Note};
use super::*;
use crate::lean::tui::graph::office::art::Art;

fn scene(suite: Suite, state: State, act: Act) -> Scene {
    Scene {
        drowsy: false,
        queue: 0,
        suite,
        state,
        act,
        agent: &cast::LEAD,
        board: Board {
            notes: vec![Note::Passed, Note::Open],
            round: 2,
            tasks: (3, 7),
        },
        seed: 77,
        width: rooms::WIDTH,
        height: 40,
        quiet: false,
        sign: 0,
        festive: false,
        moment: None,
    }
}

fn pixels(art: &Art) -> Vec<Option<Rgb>> {
    (0..art.height())
        .flat_map(|y| (0..rooms::WIDTH).map(move |x| (x, y)))
        .map(|(x, y)| art.get(x, y))
        .collect()
}

fn light(pixels: &[Option<Rgb>]) -> f64 {
    let sum: f64 = pixels
        .iter()
        .flatten()
        .map(|&color| luminance(linear(color)))
        .sum();
    sum / pixels.len() as f64
}

#[test]
fn no_two_rooms_look_alike_and_every_one_is_alive() {
    let mut seen = std::collections::HashSet::new();
    for suite in Suite::ALL {
        let scene = scene(suite, State::Working, Act::Edit);
        let still = pixels(&scene.paint(0).art);
        assert!(still.iter().all(Option::is_some), "{suite:?} has holes");
        let moves = (1..12).filter(|frame| pixels(&scene.paint(frame * 4).art) != still);
        assert!(moves.count() > 5, "{suite:?} stands still");
        assert!(seen.insert(still), "{suite:?} looks like another room");
    }
}

#[test]
fn a_queue_and_somebody_asleep_change_the_picture_but_hide_nobody() {
    // The rooms that belong to nobody have no agent.
    const SHARED: [Suite; 5] = [
        Suite::Canteen,
        Suite::PingPong,
        Suite::Standup,
        Suite::Copy,
        Suite::Reception,
    ];
    let offices = Suite::ALL
        .into_iter()
        .filter(|suite| !SHARED.contains(suite));
    for suite in offices {
        let awake = scene(suite, State::Working, Act::Edit);
        let picture = awake.paint(0);
        let usual = pixels(&picture.art);
        let drowsy = scene(suite, State::Working, Act::Edit);
        let drowsy = Scene {
            drowsy: true,
            ..drowsy
        };
        assert_ne!(pixels(&drowsy.paint(0).art), usual, "{suite:?}");
        for width in [100, 120] {
            let line = |queue| Scene {
                queue,
                width,
                ..scene(suite, State::Working, Act::Edit)
            };
            let (alone, awaited) = (line(0).paint(0), line(5).paint(0));
            assert_ne!(pixels(&alone.art), pixels(&awaited.art), "{suite:?}");
            // The head of the agent stays as it was.
            let changed = (alone.agent..alone.agent + 14)
                .flat_map(|x| (0..awake.height / 2).map(move |y| (x, y)))
                .filter(|&(x, y)| alone.art.get(x, y) != awaited.art.get(x, y));
            assert!(changed.count() < 30, "{suite:?} {width}");
        }
    }
}

#[test]
fn closed_windows_tell_who_waits_from_what_is_done() {
    let closed = |state, seed, width| Scene {
        seed,
        width,
        height: 12,
        ..scene(Suite::Focus, state, Act::Edit)
    };
    let states = [State::Done, State::Waiting, State::Planned, State::Working];
    for seed in 0..40 {
        for width in [100, 111, 120] {
            let mut seen = std::collections::HashSet::new();
            for state in states {
                let scene = closed(state, seed, width);
                let art = scene.paint(0).art;
                let shown: Vec<_> = (0..12)
                    .flat_map(|y| (0..width).map(move |x| (x, y)))
                    .map(|(x, y)| art.get(x, y))
                    .collect();
                assert!(shown.iter().all(Option::is_some), "{state:?} {seed}");
                assert!(seen.insert(shown), "{state:?} {seed} {width}");
            }
        }
    }
    // Behind the sign with the changes there is only wall.
    let signed = Scene {
        sign: 44,
        ..closed(State::Done, 3, 120)
    };
    let art = signed.paint(0).art;
    let wall = |x: i32| (0..12).map(|y| art.get(x, y)).collect::<Vec<_>>();
    let bricks: std::collections::HashSet<_> = (120 - 44..120).map(wall).collect();
    assert!(bricks.len() <= 4, "{}", bricks.len());
    // Whoever waits walks from one window to the next.
    let waits = closed(State::Waiting, 5, 120);
    let places: std::collections::HashSet<_> = (0..12)
        .map(|turn| pixels(&waits.paint(turn * 90).art))
        .collect();
    assert!(places.len() > 2);
}

#[test]
fn approvals_and_returned_work_are_scenes_of_their_own() {
    for suite in jobs::OFFICES.iter().map(|(suite, _)| *suite) {
        for (state, moment) in [
            (State::Done, Moment::Approved),
            (State::Working, Moment::SentBack),
        ] {
            let at = |since: Option<i32>| {
                let moment = since.map(|since| (moment, since));
                let scene = Scene {
                    moment,
                    width: 100,
                    ..scene(suite, state, Act::Edit)
                };
                pixels(&scene.paint(8).art)
            };
            let usual = at(None);
            let last = (Moment::LASTS_MS / 100) as i32;
            for since in (12..last - 8).step_by(6) {
                assert!(at(Some(since)) != usual, "{suite:?} {moment:?} {since}");
            }
        }
        // It is bright where somebody cheers, and dark when they are gone.
        let cheers = Scene {
            festive: true,
            ..scene(suite, State::Done, Act::Edit)
        };
        let evening = scene(suite, State::Done, Act::Edit);
        let light = |scene: &Scene| light(&pixels(&scene.paint(8).art));
        assert!(light(&cheers) > light(&evening) * 1.2, "{suite:?}");
    }
}

#[test]
fn what_somebody_does_is_seen_in_the_room() {
    let mut seen = std::collections::HashSet::new();
    for act in Act::ALL {
        let scene = scene(Suite::ALL[0], State::Working, act);
        assert!(
            seen.insert(pixels(&scene.paint(8).art)),
            "{act:?} looks like another act"
        );
    }
    for state in [
        State::Asking,
        State::Failed,
        State::Reviewing,
        State::Waiting,
        State::Done,
    ] {
        let scene = scene(Suite::ALL[0], state, Act::Edit);
        assert!(
            seen.insert(pixels(&scene.paint(8).art)),
            "{state:?} looks like another state"
        );
    }
}

#[test]
fn lights_are_on_where_people_work_and_off_where_nobody_does() {
    for suite in jobs::OFFICES.iter().map(|(suite, _)| *suite) {
        let shown = |state| light(&pixels(&scene(suite, state, Act::Edit).paint(8).art));
        let dark = shown(State::Done).max(shown(State::Waiting));
        for state in [State::Working, State::Reviewing, State::Asking] {
            let bright = shown(state);
            assert!(
                bright > dark * 1.3,
                "{suite:?} {state:?}: {bright:.3} and {dark:.3}"
            );
        }
    }
}

#[test]
fn every_pose_is_a_whole_person_of_its_own() {
    use super::people::{Person, Pose};
    let mut seen = std::collections::HashSet::new();
    for pose in Pose::ALL {
        for tick in 0..60 {
            let mut art = Art::new(80, 60);
            Person::new(&cast::LEAD, pose, tick).stand(&mut art, 30, 50);
            let painted: Vec<_> = (0..60)
                .flat_map(|y| (0..80).map(move |x| (x, y)))
                .filter(|&(x, y)| art.get(x, y).is_some())
                .collect();
            assert!(painted.len() > 250, "{pose:?} is hardly there");
            // Nobody stands out of the box a person has.
            let inside = |&(x, y): &(i32, i32)| (14..66).contains(&x) && (8..52).contains(&y);
            assert!(
                painted.iter().all(inside),
                "{pose:?} at {tick}: {painted:?}"
            );
            if tick == 0 {
                seen.insert(painted);
            }
        }
    }
    assert!(
        seen.len() * 4 > Pose::ALL.len() * 3,
        "{} of {}",
        seen.len(),
        Pose::ALL.len()
    );
}

#[test]
fn engineers_differ_and_a_plan_gives_neighbours_different_people() {
    let view = team();
    let units = crate::lean::tui::work_units::WorkUnits::new(&view);
    let tenants = jobs::tenants(&view, &units.units, 0);
    let rooms: std::collections::HashSet<_> = tenants
        .values()
        .map(|(suite, _)| format!("{suite:?}"))
        .collect();
    assert_eq!(
        rooms.len(),
        tenants.len(),
        "everybody has a room of their own"
    );
    let mut looks = std::collections::HashSet::new();
    for look in cast::ENGINEERS.iter() {
        let mut art = Art::new(80, 60);
        super::people::Person::new(look, super::people::Pose::Stand, 0).stand(&mut art, 30, 50);
        let shown: Vec<_> = (0..60 * 80).map(|at| art.get(at % 80, at / 80)).collect();
        assert!(looks.insert(shown), "two engineers look the same");
    }
}

#[test]
fn quadrants_show_the_office_where_octants_are_missing() {
    use crate::lean::tui::theme::PINNED_VARIABLES;
    let glyphs = |pixels: &'static str| {
        PINNED_VARIABLES.set(vec![("ANTISLOP_PIXELS", Some(pixels))]);
        let shown = text(&team(), (118, 44), 0);
        PINNED_VARIABLES.take();
        shown
    };
    let octant = |ch: char| ('\u{1cd00}'..='\u{1cde5}').contains(&ch);
    assert!(glyphs("octant").chars().any(octant));
    assert!(!glyphs("quadrant").chars().any(octant));
}

fn linear(rgb: Rgb) -> [f64; 3] {
    [16, 8, 0].map(|shift| {
        let part = f64::from((rgb >> shift) & 0xff) / 255.0;
        if part <= 0.04045 {
            part / 12.92
        } else {
            ((part + 0.055) / 1.055).powf(2.4)
        }
    })
}

fn luminance([r, g, b]: [f64; 3]) -> f64 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// WCAG contrast.
fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (a, b) = (luminance(linear(a)), luminance(linear(b)));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// CIE L*a*b* of a linear color.
fn lab([r, g, b]: [f64; 3]) -> [f64; 3] {
    let curve = |part: f64| {
        if part > 0.008856 {
            part.cbrt()
        } else {
            7.787 * part + 16.0 / 116.0
        }
    };
    let x = curve((0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.95047);
    let y = curve(luminance([r, g, b]));
    let z = curve((0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.08883);
    [116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z)]
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    let squares = a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2));
    squares.sum::<f64>().sqrt()
}

/// What people without one kind of cone see (Machado et al. 2009).
fn simulated(rgb: Rgb, kind: usize) -> [f64; 3] {
    const MATRIX: [[[f64; 3]; 3]; 3] = [
        [
            [0.152286, 1.052583, -0.204868],
            [0.114503, 0.786281, 0.099216],
            [-0.003882, -0.048116, 1.051998],
        ],
        [
            [0.367322, 0.860646, -0.227968],
            [0.280085, 0.672501, 0.047413],
            [-0.011820, 0.042940, 0.968881],
        ],
        [
            [1.255528, -0.076749, -0.178779],
            [-0.078411, 0.930809, 0.147602],
            [0.004733, 0.691367, 0.303900],
        ],
    ];
    let color = linear(rgb);
    MATRIX[kind].map(|row| {
        let parts = row.into_iter().zip(color);
        parts.map(|(a, b)| a * b).sum::<f64>().clamp(0.0, 1.0)
    })
}

#[test]
fn everything_written_below_a_room_is_readable() {
    let readable = |ink: Rgb, paper: Rgb, case: &str| {
        let contrast = contrast(ink, paper);
        assert!(contrast >= 4.5, "{case}: {ink:06x} has {contrast:.1}");
    };
    let floors: std::collections::HashSet<Rgb> = Suite::ALL
        .into_iter()
        .map(|suite| scene(suite, State::Working, Act::Edit).paint(0).floor)
        .collect();
    assert!(floors.len() > 5, "{floors:?}");
    for attention in Attention::ALL {
        for on in [false, true] {
            let case = format!("{attention:?} {on}");
            for &floor in &floors {
                let front = colors::front(attention, on, floor);
                for ink in [front.title, front.dim, front.state] {
                    readable(ink, front.paper, &case);
                }
            }
            let (paper, ink) = colors::bubble(attention, on);
            readable(ink, paper, &case);
        }
    }
}

#[test]
fn states_differ_without_color_and_for_color_blind_eyes() {
    // In words and signs.
    let mut asking = team();
    ask(&mut asking);
    let shown = open_text(&asking, (170, 60)) + &open_text(&team(), (170, 60));
    let theme = office();
    let states = [
        ("!", "needs your decision"),
        (theme.status_glyph(Health::Working.name()), "editing files"),
        (theme.status_glyph(Health::Problem.name()), "failed"),
        (theme.status_glyph(Health::Idle.name()), "queued"),
        (theme.status_glyph(Health::Done.name()), "done"),
    ];
    let signs: std::collections::HashSet<_> = states.iter().map(|(sign, _)| *sign).collect();
    assert_eq!(signs.len(), states.len(), "{states:?}");
    for (sign, words) in states {
        assert!(shown.contains(&format!("{sign} ")), "{sign}: {shown}");
        let state = format!(" · {words}");
        assert!(shown.contains(&state), "{state}: {shown}");
    }
    // And in color, for people without one kind of cone. Who is done is left
    // to the light, the sign and the word.
    use Attention::{Failed, NeedsUser, Reviewing, Waiting, Working};
    let kinds = [NeedsUser, Failed, Working, Reviewing, Waiting];
    for cone in 0..3 {
        for (index, kind) in kinds.iter().enumerate() {
            for other in &kinds[index + 1..] {
                let seen = |kind| lab(simulated(colors::signal(kind), cone));
                let apart = distance(seen(*kind), seen(*other));
                assert!(apart >= 15.0, "{kind:?}, {other:?}: {apart:.0}");
            }
        }
    }
}
