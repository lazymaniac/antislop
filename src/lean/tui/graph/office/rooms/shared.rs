//! Rooms nobody is assigned to. This is where everybody else is.

use super::*;

pub(super) fn canteen(room: &mut Set<'_>) {
    let (floor, tick) = (room.floor, room.tick);
    room.wall(
        0xd89a6c,
        Wall {
            ceiling: 0x8a7a78,
            glare: 0.3,
            ..PLAIN
        },
    );
    room.ground(0xc8b8a0, Ground::Checks(0x9a7a68));
    room.rect(0, floor - 22, WIDTH, 9, 0x4fa8a0);
    for x in (0..WIDTH).step_by(5) {
        room.rect(x, floor - 22, 1, 9, 0x7fd0c4);
    }
    for y in (floor - 22..floor - 13).step_by(4) {
        room.rect(0, y, WIDTH, 1, 0x7fd0c4);
    }
    room.rect(0, floor - 13, 56, 2, 0xfff0d8);
    room.rect(0, floor - 11, 56, 11, 0x3f6a78);
    for x in (2..54).step_by(18) {
        room.rect(x, floor - 9, 15, 8, 0x4c7c8a);
        room.rect(x + 6, floor - 8, 4, 1, 0xf0d090);
    }
    room.rect(4, 7, 34, 11, 0x3f6a78);
    room.rect(4, 7, 34, 1, 0x7fb0b8);
    room.rect(21, 8, 1, 10, 0x2c4c58);
    room.boxed(20, floor - 28, 15, 15, 0x3a3f58);
    room.rect(22, floor - 26, 11, 3, glow(0x7fe0ff));
    room.rect(26, floor - 22, 4, 3, DARK_STEEL);
    room.rect(26, floor - 17, 4, 4, 0xf0ead8);
    if (tick >> 1) % 12 < 8 {
        room.rect(27, floor - 19, 1, 2, 0x6b3b2a);
    }
    for i in 0..4 {
        room.set(26 + i, floor - 30 - (tick + i * 5) % 10, 0xf0e8f8);
    }
    room.rect(6, floor - 17, 9, 4, 0xe0483c);
    room.rect(8, floor - 19, 2, 2, 0xe8c898);
    room.rect(12, floor - 19, 2, 2, 0xe8c898);
    room.rect(42, floor - 19, 6, 6, 0x7fb0d8);
    room.line((45, floor - 19), (45, floor - 25), 0x5a9a5e, 1);
    room.disc(45, floor - 25, 2, 2, 0xff8fb0);
    room.pendant(80, 8, 0xe0483c, 0.7);
    room.pendant(108, 8, 0xe0483c, 0.45);
    let k = tick * 3 / 5 % 260;
    if k < 130 {
        room.extra((k - 14, floor - 1), someone(&ENGINEERS[5], Pose::Walk, 4));
    } else if k < 250 {
        room.extra(
            (236 - k, floor - 1),
            Person {
                flip: true,
                ..someone(&ENGINEERS[2], Pose::Walk, 2)
            },
        );
    }
    room.extra(
        (30, floor + 2),
        Person {
            mug: Some(0xffd87a),
            ..someone(&ENGINEERS[0], Pose::Talk, 2)
        },
    );
    room.extra(
        (48, floor + 3),
        Person {
            flip: true,
            mug: Some(0x7fe0ff),
            ..someone(&ENGINEERS[8], Pose::Laugh, 5)
        },
    );
    room.shadow(70, 34);
    room.extra((66, floor + 1), someone(&ENGINEERS[1], Pose::Read, 3));
    room.rect(74, floor - 10, 30, 1, 0xffe4b8);
    room.rect(74, floor - 9, 30, 2, 0xd89a5c);
    room.rect(88, floor - 7, 3, 9, STEEL);
    room.rect(83, floor + 2, 13, 1, STEEL);
    room.disc(90, floor - 12, 5, 1, 0xf0f0f4);
    room.rect(87, floor - 14, 7, 2, 0xffb040);
    room.rect(89, floor - 15, 3, 1, 0xe0483c);
    room.mug(98, floor - 10, 0xf0ead8);
    room.extra(
        (98, floor + 3),
        Person {
            flip: true,
            mug: Some(0x8af0b0),
            ..someone(&ENGINEERS[6], Pose::SipSeated, 7)
        },
    );
    cat(&mut room.art, (58, floor + 4), 0xe0944a, false, tick);
}

pub(super) fn standup(room: &mut Set<'_>) {
    let (floor, tick) = (room.floor, room.tick);
    room.wall(
        0x7f93b8,
        Wall {
            ceiling: 0x8a94b8,
            glare: 0.45,
            ..PLAIN
        },
    );
    room.ground(0x5a6a90, Ground::Carpet(0x647498));
    room.window(
        86,
        8,
        30,
        18,
        Window {
            panes: 3,
            moon: true,
            ..WINDOW
        },
    );
    room.rect(8, 7, 48, 25, 0x7a80a0);
    room.rect(9, 8, 46, 23, 0xf4f6fa);
    const PAPERS: [Rgb; 4] = [0xffd860, 0xff9ab8, 0x8ae0c0, 0x9ac0ff];
    for (column, (head, notes)) in (0..).zip([(0x8a98d8, 2), (0xffb84c, 3), (0x5fc878, 5)]) {
        let x = 10 + column * 15;
        room.rect(x, 9, 14, 2, head);
        for note in 0..notes {
            let paper = PAPERS[((note + column) % 4) as usize];
            room.rect(x + 1 + note % 2 * 7, 13 + note / 2 * 6, 5, 5, paper);
        }
    }
    // One note moves on to the next column.
    let moved = (tick % 120 * 7 / 40).min(15);
    room.rect(18 + moved, 19, 5, 5, 0xff8a6a);
    room.extra(
        (62, floor + 2),
        Person {
            flip: true,
            ..someone(&ENGINEERS[2], Pose::Talk, 1)
        },
    );
    room.extra((12, floor + 3), someone(&ENGINEERS[7], Pose::Point, 2));
    room.extra(
        (78, floor + 3),
        Person {
            flip: true,
            ..someone(&ENGINEERS[5], Pose::Sip, 6)
        },
    );
    room.extra(
        (96, floor + 2),
        Person {
            flip: true,
            mug: Some(0xe0483c),
            ..someone(&ENGINEERS[4], Pose::Laugh, 3)
        },
    );
    room.plant(113, floor + 3, Plant::Palm, 0x5aa868);
    room.water_cooler(38);
}

pub(super) fn pingpong(room: &mut Set<'_>) {
    let (floor, tick) = (room.floor, room.tick);
    room.wall(
        0xc86a5a,
        Wall {
            low: Some((10, 0x9a4a48)),
            ceiling: 0x6a5a70,
            glare: 0.3,
            ..PLAIN
        },
    );
    room.ground(0x7a6a90, Ground::Carpet(0x84749a));
    room.window(42, 7, 36, 14, Window { panes: 4, ..WINDOW });
    room.rect(8, 8, 22, 12, 0x2a3458);
    room.rect(10, 10, 6, 8, glow(0xffd860));
    room.rect(20, 10, 6, 8, glow(0xffd860));
    room.rect(12, 11, 2, 6, glow(0x2a3458));
    room.rect(22, 12, 3, 1, glow(0x2a3458));
    room.rect(21, 15, 3, 1, glow(0x2a3458));
    let heights = [2, 7, 11, 13, 13, 10, 5, 0, 5, 8, 7, 4];
    let k = tick % 24;
    let a = k % 12;
    let l = k < 12;
    let bx = if l { 30 + a * 5 } else { 85 - a * 5 };
    let y = floor - 11;
    room.extra(
        (12, floor + 3),
        someone(
            &ENGINEERS[9],
            if l && a < 4 { Pose::Point } else { Pose::Talk },
            1,
        ),
    );
    room.extra(
        (92, floor + 3),
        Person {
            flip: true,
            ..someone(
                &ENGINEERS[8],
                if !l && a < 4 { Pose::Point } else { Pose::Talk },
                2,
            )
        },
    );
    room.shadow(34, 54);
    room.rect(33, y, 56, 1, 0xffffff);
    room.rect(33, y + 1, 56, 3, 0x2f8a6a);
    room.rect(60, y - 5, 1, 5, 0xf0f4fa);
    room.rect(38, y + 4, 3, floor - y - 1, 0x4a5a78);
    room.rect(81, y + 4, 3, floor - y - 1, 0x4a5a78);
    room.rect(bx, y - 2 - heights[a as usize], 2, 2, glow(0xffffff));
    room.plant(113, floor + 3, Plant::Cactus, 0x5aa868);
    cat(&mut room.art, (46, floor + 4), 0x5a5470, false, tick);
}

pub(super) fn copy(room: &mut Set<'_>) {
    let (floor, tick) = (room.floor, room.tick);
    room.wall(
        0x8a94b8,
        Wall {
            ceiling: 0x8a94b8,
            glare: 0.45,
            panels: 20,
            ..PLAIN
        },
    );
    room.ground(0xb8bcd0, Ground::Checks(0xa0a6c0));
    room.printer(12);
    room.printer(36);
    room.water_cooler(64);
    room.rect(12, 7, 44, 8, 0x7a80a0);
    room.rect(13, 8, 42, 6, 0xe8dcc0);
    for i in 0..6 {
        room.rect(
            14 + i * 7,
            9,
            5,
            4,
            [0xffd860, 0xff9ab8, 0x8ae0c0, 0x9ac0ff, 0xf6f4ec, 0xffb84c][i as usize],
        );
    }
    room.shelf((96, 6), (22, floor - 6), 9, 0x7a84a8);
    let k = tick * 7 / 10 % 150;
    let l = k < 75;
    room.extra(
        (
            if l {
                56 + k * 7 / 20
            } else {
                82 - (k - 75) * 7 / 20
            },
            floor + 3,
        ),
        Person {
            flip: !l,
            ..someone(&ENGINEERS[7], if l { Pose::Carry } else { Pose::Walk }, 1)
        },
    );
    room.extra(
        (28, floor + 2),
        Person {
            item: Some(0xe2a63c),
            ..someone(&ENGINEERS[3], Pose::Read, 4)
        },
    );
    room.plant(88, floor + 3, Plant::Palm, 0x5aa868);
}

pub(super) fn reception(room: &mut Set<'_>) {
    let floor = room.floor;
    room.wall(
        0x4f6a8a,
        Wall {
            ceiling: 0x8a94b8,
            glare: 0.45,
            panels: 24,
            ..PLAIN
        },
    );
    room.ground(0xb8bcd0, Ground::Checks(0xa0a6c0));
    const SIGN: [&str; 5] = [
        "aaa.n..n.ttttt.i..sss.l....ooo.ppp.",
        "a.a.nn.n...t...i.s....l...o...op..p",
        "aaa.n.nn...t...i..ss..l...o...oppp.",
        "a.a.n..n...t...i....s.l...o...op...",
        "a.a.n..n...t...i.sss..lll..ooo.p...",
    ];
    room.stamp(63, 8, &SIGN, |letter| {
        (letter != b'.').then_some(glow(0xa4dfcc))
    });
    room.light(Light::round((84, 10), (46, 22), [0.5, 1.0, 0.85], 0.6));
    room.shadow(20, 44);
    room.rect(20, floor - 14, 44, 2, 0xffe4c0);
    room.rect(20, floor - 12, 44, 14, 0xc8845c);
    room.rect(20, floor - 12, 44, 1, 0x7a4a38);
    for x in (24..62).step_by(5) {
        room.rect(x, floor - 11, 1, 12, 0xa86a48);
    }
    room.extra((34, floor - 3), someone(&PROJECT_MANAGER, Pose::Phone, 2));
    room.rect(20, floor - 14, 44, 2, 0xffe4c0);
    room.rect(20, floor - 12, 44, 14, 0xc8845c);
    for x in (24..62).step_by(5) {
        room.rect(x, floor - 11, 1, 12, 0xa86a48);
    }
    room.rect(50, floor - 20, 9, 6, 0xd8dce8);
    room.rect(22, floor - 19, 4, 5, 0x5fa8d8);
    room.disc(24, floor - 21, 3, 2, 0xff8fb0);
    room.sofa(76, 30, 0x3f8a8a);
    room.plant(72, floor + 3, Plant::Palm, 0x5aa868);
    room.door(102, 0x7a8ab8);
    // A parcel comes in, and whoever brought it leaves without.
    let way = room.tick / 2 % 170;
    if way < 42 {
        room.extra(
            (104 - way, floor + 3),
            Person {
                flip: true,
                ..someone(&ENGINEERS[4], Pose::Carry, 3)
            },
        );
    } else if way < 84 {
        room.extra((20 + way, floor + 3), someone(&ENGINEERS[4], Pose::Walk, 3));
    }
}
