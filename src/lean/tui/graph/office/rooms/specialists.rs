//! The rooms of those with a role of their own.

use super::*;

pub(super) fn lead(room: &mut Set<'_>) {
    let (floor, tick) = (room.floor, room.tick);
    room.wall(
        0x5a4a6e,
        Wall {
            low: Some((9, 0x7a4a44)),
            ceiling: 0x5a5470,
            glare: 0.2,
            ..PLAIN
        },
    );
    room.ground(0x9a6242, Ground::Planks);
    room.window(
        30,
        6,
        48,
        20,
        Window {
            panes: 3,
            moon: true,
            frame: 0xe0d8d0,
            ..WINDOW
        },
    );
    room.rect(84, 5, 32, 23, 0x22263e);
    // The dashboards: how far the whole plan is.
    for (x, y) in [(85, 6), (100, 6), (85, 17), (100, 17)] {
        room.rect(x, y, 14, 10, glow(0x16244a));
    }
    for bar in 0..6 {
        let tall = 2 + noise(bar + tick / 30) % 6;
        room.rect(86 + bar * 2, 15 - tall, 1, tall, glow(0x5fe08a));
    }
    for x in 0..12 {
        let y = 11 + wave((x + tick / 3) as f32 / 2.0, 2.5);
        room.set(101 + x, y, glow(0xffd27a));
    }
    let (done, total) = room.board.tasks;
    let share = |width: i32| (width * done as i32 / (total as i32).max(1)).min(width);
    for (y, long, color) in [(19, share(12), 0x5fe08a), (22, 5, 0xffd27a), (25, 0, 0)] {
        room.rect(86, y, 12, 1, glow(0x3a4a80));
        room.rect(86, y, long, 1, glow(color));
    }
    room.disc(107, 22, 3, 3, glow(0x5fe08a));
    room.rect(107, 18, 4, 4, glow(0xffd27a));
    room.disc(107, 22, 1, 1, glow(0x16244a));
    let power = room.power(0.5, 0.35);
    room.light(Light::round((100, 16), (34, 26), [0.4, 0.7, 1.0], power));
    room.shelf((5, 8), (18, floor - 8), 10, 0x9a5a40);
    room.place(
        34,
        if room.act == Act::Talk {
            Pose::Phone
        } else {
            Pose::StandType
        },
    );
    let y = room.desk(50, 34, 0xc8845c, Desk { height: 15, ..DESK });
    room.monitor_showing(
        (56, y),
        18,
        12,
        if room.live { Act::Plan } else { room.act },
    );
    room.hot = (64, y - 6);
    room.desk_lamp(79, y, false, 0xffd060);
    room.mug(51, y, 0xe0483c);
    room.rect(26, floor + 1, 70, 4, 0x3f6a8a);
    room.rect(26, floor + 1, 70, 1, 0x7fb0c8);
    room.plant(108, floor + 3, Plant::Palm, 0x4fa060);
}

pub(super) fn war(room: &mut Set<'_>) {
    let (floor, tick) = (room.floor, room.tick);
    room.wall(
        0x6a7a9a,
        Wall {
            ceiling: 0x7a84a4,
            glare: 0.35,
            ..PLAIN
        },
    );
    room.ground(0x7a6a70, Ground::Carpet(0x84747a));
    room.rect(5, 5, 66, 25, 0x9a6240);
    room.rect(6, 6, 64, 23, 0xe0b078);
    for i in 0..60 {
        room.set(6 + noise(i) % 64, 6 + noise(i * 7) % 23, 0xc8965c);
    }
    // Notes on a cork board, and the red thread between them.
    const NOTES: [(i32, i32, Rgb); 10] = [
        (9, 9, 0xffd860),
        (19, 11, 0xff9ab8),
        (29, 8, 0x8ae0c0),
        (40, 11, 0xffd860),
        (50, 8, 0x9ac0ff),
        (60, 11, 0xff9ab8),
        (12, 20, 0x9ac0ff),
        (23, 21, 0xffd860),
        (45, 21, 0x8ae0c0),
        (56, 20, 0xffd860),
    ];
    const THREADS: [(usize, usize); 9] = [
        (0, 6),
        (6, 7),
        (1, 7),
        (7, 8),
        (3, 8),
        (8, 9),
        (5, 9),
        (2, 3),
        (4, 5),
    ];
    for (x, y, color) in NOTES {
        room.rect(x, y, 7, 6, color);
        room.rect(x + 1, y + 2, 5, 1, shaded(color, 0.45));
        room.rect(x + 1, y + 4, 3, 1, shaded(color, 0.35));
    }
    room.rect(33, 18, 8, 8, 0xf6f4ec);
    room.rect(34, 19, 6, 5, 0x5a7aa8);
    room.disc(37, 21, 1, 1, 0xf0c09a);
    room.rect(35, 23, 4, 1, 0xe0644c);
    for (from, to) in THREADS {
        let pin = |note: usize| (NOTES[note].0 + 3, NOTES[note].1);
        room.line(pin(from), pin(to), 0xe03a3a, 1);
    }
    for (x, y, _) in NOTES {
        room.set(x + 3, y, 0xffffff);
    }
    room.rect(80, 5, 36, 20, 0x7a80a0);
    room.rect(81, 6, 34, 18, 0xf4f6fa);
    for (i, (x, y, l, c)) in (0..).zip([
        (83, 9, 14, 0x5fc878),
        (90, 12, 14, 0x7fb0ff),
        (97, 15, 12, 0xffb84c),
        (87, 18, 24, 0xff8fb0),
    ]) {
        room.rect(
            x,
            y,
            if room.live {
                l.min(((tick >> 2) + i * 9) % 46)
            } else {
                l
            },
            2,
            c,
        );
    }
    room.rect(108, 7, 1, 16, 0xe03a3a);
    room.place(72, Pose::Point);
    room.shadow(16, 42);
    let y = floor - 9;
    room.rect(14, y, 46, 1, 0xffe0b0);
    room.rect(14, y + 1, 46, 2, 0xc8885c);
    room.rect(14, y + 3, 46, 1, 0x5a3a34);
    room.rect(18, y + 4, 3, floor - y - 1, 0x8a5a40);
    room.rect(53, y + 4, 3, floor - y - 1, 0x8a5a40);
    for (x, hh, c) in [
        (24, 8, 0x8a90b0),
        (29, 12, 0xb8bcd0),
        (34, 6, 0x8a90b0),
        (39, 9, 0xa0a6c4),
    ] {
        room.rect(x, y - hh, 4, hh, c);
        room.rect(x, y - hh, 1, hh, lit(c, 0.4));
        for k in (2..hh - 1).step_by(2) {
            room.set(x + 2, y - hh + k, glow(0xffd27a));
        }
    }
    room.rect(46, y - 1, 9, 1, 0xffffff);
    room.mug(18, y, 0xb89af0);
    room.desk_lamp(60, y, false, 0xb89af0);
    room.hot = (34, y - 10);
    room.plant(111, floor + 3, Plant::Bush, 0x5aa868);
}

pub(super) fn quality(room: &mut Set<'_>) {
    let (floor, tick, live) = (room.floor, room.tick, room.live);
    room.wall(
        0x8aa0a8,
        Wall {
            tiles: true,
            ceiling: 0x8a98a8,
            glare: 0.4,
            ..PLAIN
        },
    );
    room.ground(0x8a94a4, Ground::Checks(0x7a8494));
    room.board(5, 7);
    room.rect(59, 5, 18, 13, 0x22263e);
    room.screen(60, 6, 16, 11, room.act);
    let y = floor - 9;
    let off = if live { tick % 16 } else { 0 };
    room.shadow(56, 62);
    room.rect(54, y, 66, 4, 0x3a4060);
    room.rect(54, y, 66, 1, 0x7a84a8);
    for x in (57..120).step_by(6) {
        room.disc(x, y + 2, 1, 1, 0x9aa4c4);
    }
    room.rect(58, y + 4, 3, floor - y - 1, 0x6a7498);
    room.rect(108, y + 4, 3, floor - y - 1, 0x6a7498);
    for i in -1..5 {
        let x = 46 + i * 16 + off;
        let n = noise(1000 + i - if live { tick / 16 } else { 0 }) % 4;
        let past = x > 86;
        if !(52..=111).contains(&x) {
            continue;
        }
        let c = if past {
            if n == 0 { 0xf0604f } else { 0x5fc878 }
        } else {
            [0xffc84c, 0x7fb0ff, 0xff8fb0, 0xb89af0][n as usize]
        };
        room.rect(x, y - 8, 9, 8, c);
        room.rect(x, y - 8, 9, 1, lit(c, 0.5));
        room.rect(x + 8, y - 7, 1, 7, shaded(c, 0.3));
        room.rect(x + 2, y - 6, 4, 1, 0xffffff);
        room.rect(x + 2, y - 4, 3, 1, lit(c, 0.6));
        if past && n == 0 {
            room.rect(x + 3, y - 3, 3, 2, 0xffffff);
        }
    }
    room.boxed(80, y - 24, 14, 9, 0xe0e4ee);
    room.rect(82, y - 22, 10, 3, 0x1c2848);
    room.rect(
        83,
        y - 21,
        (tick >> 1) % 8 + 1,
        1,
        room.while_live(0x5fe08a),
    );
    room.rect(78, y - 24, 2, 26, 0x6a7498);
    room.rect(94, y - 24, 2, 26, 0x6a7498);
    if live {
        for j in 0..14 {
            room.mist(
                (83, y - 15 + j),
                (8, 1),
                glow(0x6affd0),
                0.45 - j as f32 * 0.02,
            );
        }
        room.light(Light::round((87, y - 6), (22, 20), [0.4, 1.0, 0.8], 0.7));
    }
    room.place(35, Pose::Magnify);
    room.hot = (87, y - 16);
    room.desk_lamp(60, y, true, 0x3f9a78);
    room.boxed(102, 7, 14, 12, 0x5fc878);
    room.stamp(
        105,
        10,
        &[
            "......w", ".....ww", "w...ww.", "ww.ww..", ".www...", "..w....",
        ],
        |letter| (letter == b'w').then_some(0xffffff),
    );
    room.plant(14, floor + 3, Plant::Cactus, 0x5aa868);
}

pub(super) fn qa(room: &mut Set<'_>) {
    let (floor, tick) = (room.floor, room.tick);
    room.wall(
        0x9aa8c0,
        Wall {
            ceiling: 0x8a94b0,
            glare: 0.35,
            ..PLAIN
        },
    );
    room.ground(0x6e7a90, Ground::Checks(0x647086));
    for x in -8..WIDTH {
        for j in 0..4 {
            room.set(
                x + j,
                floor - 6 + j,
                if (x + 200) % 10 < 5 {
                    0xffc83c
                } else {
                    0x2a2a40
                },
            );
        }
    }
    room.rect(0, floor - 7, WIDTH, 1, 0x3a4058);
    room.rect(0, floor - 2, WIDTH, 2, 0x4a5270);
    room.board(5, 7);
    let k = tick % 48;
    // The press comes down on the rubber duck, and up again.
    let d = match k {
        _ if !room.live => 0,
        0..8 => k,
        8..14 => 8,
        14..30 => 8 - (k - 14) / 2,
        _ => 0,
    };
    let q = d > 7;
    room.shadow(58, 34);
    room.rect(58, 3, 4, floor - 1, 0xe8a83c);
    room.rect(58, 3, 1, floor - 1, 0xffe0a0);
    room.rect(88, 3, 4, floor - 1, 0xe8a83c);
    room.rect(91, 3, 1, floor - 1, 0x9a6a2c);
    room.rect(56, 3, 38, 5, 0xf0b84c);
    room.rect(56, 3, 38, 1, 0xffe8b0);
    room.rect(60, 5, 6, 1, 0x8a5a2c);
    room.rect(73, 8, 5, 6 + d, STEEL);
    room.rect(73, 8, 1, 6 + d, 0xf0f4fa);
    room.boxed(64, 13 + d, 23, 4, 0xc8d0e4);
    room.boxed(63, floor - 9, 25, 10, 0x6a7498);
    room.rect(64, floor - 9, 23, 1, 0xb0bcd8);
    room.rect(
        74,
        floor - 5,
        4,
        3,
        glow(if q { 0xff5f5f } else { 0x5fe08a }),
    );
    let by = floor - 9;
    if !q {
        room.disc(74, by - 4, 5, 3, 0xffd23c);
        room.disc(78, by - 9, 3, 3, 0xffd23c);
        room.rect(81, by - 9, 4, 2, 0xf0803c);
        room.set(79, by - 10, INK);
        room.rect(70, by - 5, 4, 1, 0xffec90);
        room.rect(69, by - 7, 2, 2, 0xffd23c);
    } else {
        room.disc(75, by - 3, 8, 2, 0xffd23c);
        room.rect(80, by - 5, 3, 2, 0xffd23c);
        room.set(81, by - 5, INK);
        room.rect(84, by - 4, 3, 1, 0xf0803c);
        if room.live {
            for i in 0..5 {
                room.line(
                    (75 + (i - 2) * 7, by - 7 - i % 2 * 2),
                    (75 + (i - 2) * 9, by - 10 - i % 2 * 3),
                    glow(0xffffff),
                    1,
                );
            }
        }
    }
    room.place(40, Pose::Clipboard);
    room.hot = (75, by - 6);
    room.desk_lamp(98, floor - 11, true, 0x4c8ad0);
    room.shadow(94, 24);
    room.rect(94, floor - 11, 25, 2, 0xe0e4ee);
    room.rect(94, floor - 9, 25, 1, 0x7a84a8);
    room.rect(96, floor - 8, 2, 10, 0x8a94b8);
    room.rect(115, floor - 8, 2, 10, 0x8a94b8);
    for i in 0..3 {
        let x = 104 + i * 5;
        room.rect(x, floor - 19, 4, 8, 0x22263e);
        room.rect(
            x + 1,
            floor - 18,
            2,
            6,
            glow([0x5fe08a, 0xff6a5f, 0x7fb0ff][((i + (tick >> 4)) % 3) as usize]),
        );
    }
    room.rect(98, 7, 20, 12, 0xffc83c);
    room.line((108, 8), (102, 17), INK, 1);
    room.line((108, 8), (114, 17), INK, 1);
    room.rect(102, 17, 13, 1, INK);
    room.rect(108, 11, 1, 3, INK);
    room.set(108, 15, INK);
}

pub(super) fn sec(room: &mut Set<'_>) {
    let (floor, tick) = (room.floor, room.tick);
    room.wall(
        0x35486e,
        Wall {
            low: Some((8, 0x2c3c60)),
            panels: 24,
            ceiling: 0x2a3658,
            glare: 0.05,
            ..PLAIN
        },
    );
    room.ground(0x4a587c, Ground::Checks(0x425070));
    room.board(90, 6);
    room.rect(28, 4, 52, 25, 0x161a30);
    for i in 0..6 {
        let x = 29 + i % 3 * 17;
        let y = 5 + (i / 3) * 12;
        room.rect(x, y, 16, 11, glow(0x1c3a4c));
        let n = noise(2000 + i);
        room.rect(x, y + 7, 16, 4, glow(0x2a5a68));
        room.rect(x + 2 + n % 7, y + 4, 5, 4, glow(0x5ab0a8));
        room.rect(x + 11, y + 3 + n % 2, 3, 5, glow(0x4a98a0));
        if i == (tick / 24) % 6 {
            let z = (tick >> 1) % 12;
            room.rect(x + 1 + z, y + 5, 3, 4, glow(0xd8fff0));
            room.rect(x + 1 + z, y + 3, 2, 2, glow(0xffd8b0));
        }
        if (tick + i * 17) % 70 < 3 {
            room.mist((x, y), (16, 11), glow(0xb8fff0), 0.3);
        }
        room.set(
            x + 14,
            y + 1,
            glow(if (tick >> 3) % 2 == 1 {
                0xff5f5f
            } else {
                0x5a2030
            }),
        );
    }
    let power = room.power(0.75, 0.45);
    room.light(Light::round((54, 16), (56, 30), [0.3, 0.9, 0.85], power));
    let vx = 11;
    let vy = floor - 12;
    room.disc(vx, vy, 13, 13, 0x6a7698);
    room.disc(vx, vy, 12, 12, 0xa8b4d4);
    room.disc(vx, vy, 9, 9, 0x8490b4);
    for k in 0..6 {
        let turned = if room.live { tick as f32 / 40.0 } else { 0.0 };
        let angle = k as f32 * std::f32::consts::FRAC_PI_3 + turned;
        let tip = (vx + wave(angle + QUARTER, 8.0), vy + wave(angle, 8.0));
        room.line((vx, vy), tip, 0xe0e8f8, 1);
    }
    room.disc(vx, vy, 3, 3, 0xf0c050);
    room.disc(vx, vy, 1, 1, 0x8a5a2c);
    room.chair(34, 0x3a4a78);
    room.place(36, Pose::Type);
    let y = room.desk(51, 34, 0x7a86b0, DESK);
    room.laptop(55, y);
    room.hot = (63, y - 5);
    room.desk_lamp(80, y, false, 0x3fe08a);
    room.disc(74, y - 2, 3, 1, 0xf0a8c8);
    room.rect(73, y - 3, 3, 1, 0xffffff);
    let br = (tick >> 3) % 2;
    room.rect(92, floor - 4 - br, 16, 7 + br, 0xc8844c);
    room.rect(106, floor - 9, 9, 9, 0xc8844c);
    room.rect(113, floor - 5, 5, 4, 0xe8b080);
    room.rect(117, floor - 5, 1, 2, INK);
    room.rect(105, floor - 10, 3, 7, 0x7a4630);
    room.rect(110, floor - 6, 3, 1, INK);
    room.rect(92, floor + 2, 22, 2, 0x8a5230);
    room.rect(105, floor, 4, 2, 0x3f8fd0);
    room.rect(106, floor + 2, 2, 1, 0xffd860);
    room.rect(88, floor - 1 + br * 2, 5, 2, 0x7a4630);
}

pub(super) fn writer(room: &mut Set<'_>) {
    let (floor, tick) = (room.floor, room.tick);
    room.wall(
        0x6a7a5e,
        Wall {
            low: Some((9, 0x8a5a44)),
            stripes: 8,
            ceiling: 0x5a5a54,
            glare: 0.1,
            ..PLAIN
        },
    );
    room.ground(0x8a5a40, Ground::Planks);
    room.window(
        6,
        7,
        22,
        18,
        Window {
            rain: true,
            panes: 2,
            bar: Some(0.45),
            frame: 0xe8dcc8,
            sky: &[0x1e2850, 0x2c3a68, 0x44547c],
            ..WINDOW
        },
    );
    room.board(74, 6);
    for i in 0..2 {
        let x = 48 - i % 3 * 8 - 6;
        let y = 6 + (i / 3) * 11;
        let s = if (tick + i * 9) % 50 < 6 { 1 } else { 0 };
        room.rect(x + s, y, 7, 9, 0xf8f4e8);
        room.rect(x + 1 + s, y + 2, 5, 1, 0x9a94a8);
        room.rect(x + 1 + s, y + 4, 4, 1, 0x9a94a8);
        room.rect(
            x + 1 + s,
            y + 6,
            3,
            1,
            if i % 2 == 1 { 0xe0483c } else { 0x9a94a8 },
        );
        room.set(x + 3, y, 0xe0483c);
    }
    room.shelf((101, 6), (17, floor - 6), 10, 0x9a6240);
    room.chair(30, 0xc8844c);
    room.place(
        32,
        if room.act == Act::Read {
            Pose::Read
        } else {
            Pose::Type
        },
    );
    let y = room.desk(49, 42, 0xb8744c, DESK);
    room.boxed(53, y - 9, 18, 8, 0x4a8a88);
    room.rect(55, y - 7, 14, 2, 0x2a4a50);
    for i in 0..5 {
        room.rect(55 + i * 3, y - 4, 2, 1, 0xf0ead8);
    }
    room.rect(52, y - 11, 20, 2, 0x2a3a48);
    let n = (tick >> 1) % 9;
    room.rect(56, y - 20, 12, 9, 0xfdf8ec);
    for j in 0..4 {
        room.rect(
            57,
            y - 19 + j * 2,
            if j == 3 {
                if room.live { n } else { 4 }
            } else {
                9 - j % 3
            },
            1,
            0x7a7488,
        );
    }
    room.hot = (62, y - 14);
    room.rect(76, y - 6, 9, 6, 0xf8f4e8);
    for j in 0..3 {
        room.rect(76, y - 5 + j * 2, 9, 1, 0xc8c0b0);
    }
    room.desk_lamp(86, y, false, 0xe2b04a);
    room.mugs(44, floor + 3);
    for (x, yy) in [
        (70, floor + 3),
        (78, floor + 2),
        (25, floor + 3),
        (95, floor + 3),
    ] {
        room.disc(x, yy, 1, 1, 0xf6f0e4);
        room.set(x + 1, yy + 1, 0xb8b0a8);
    }
    if room.live {
        // A paper plane.
        let way = tick * 6 / 5 % 140;
        let (x, y) = (130 - way, 14 + wave(way as f32 / 14.0, 5.0));
        room.rect(x, y, 8, 1, 0xffffff);
        room.rect(x + 2, y + 1, 4, 1, 0xc8d0f0);
        room.rect(x + 5, y - 1, 3, 1, 0xffffff);
    }
}
