//! Where the engineers work. No two of these rooms look alike.

use super::*;

pub(super) fn focus(room: &mut Set<'_>) {
    let (floor, tick) = (room.floor, room.tick);
    room.wall(
        0x4c4484,
        Wall {
            low: Some((9, 0x3a3470)),
            panels: 30,
            ceiling: 0x3a3660,
            glare: 0.1,
            ..PLAIN
        },
    );
    room.ground(0x5a4a72, Ground::Carpet(0x64527e));
    for x in 0..WIDTH {
        let hue = (x as f32 / WIDTH as f32 + tick as f32 / 90.0).fract() * 2.0;
        let warm = mix(0xff5fa8, 0x9a6cff, hue.min(1.0));
        let led = mix(warm, 0x5fd8ff, (hue - 1.0).max(0.0));
        room.set(x, 3, glow(led));
    }
    let power = room.power(0.45, 0.3);
    room.light(Light::round(
        (WIDTH / 2, 2),
        (90, 16),
        [0.8, 0.4, 0.9],
        power,
    ));
    {
        let (x, y) = room.frame(6, 8, 18, 14);
        let (w, h) = (16, 12);
        room.rect(x, y, w, h, 0x3a2468);
        room.disc(x + 8, y + 6, 5, 5, 0xffb45a);
        room.rect(x, y + 6, w, 1, 0x3a2468);
        room.rect(x + 2, y + 8, 12, 1, 0x3a2468);
        room.rect(x, y + 10, w, 2, 0xff5fa8);
    };
    room.board(91, 7);
    room.chair(27, 0xd0567e);
    room.place(29, Pose::Type);
    let y = room.desk(44, 44, 0x7a6ab0, DESK);
    room.monitor(47, y, 20, 13);
    room.monitor_showing(
        (70, y),
        14,
        17,
        if room.state == State::Working {
            Act::Run
        } else {
            room.act
        },
    );
    room.keyboard(49, y, 11);
    room.hot = (58, y - 8);
    room.desk_lamp(87, y, false, 0xff5fa8);
    room.mugs(36, floor + 3);
    room.shadow(98, 14);
    room.boxed(99, floor - 14, 12, 16, 0x2c2748);
    for yy in [floor - 10, floor - 4] {
        room.disc(
            105,
            yy,
            2,
            2,
            glow([0xff5fa8, 0x5fd8ff, 0x7ff0c8][(((tick >> 2) + yy) % 3) as usize]),
        );
        room.set(105, yy, glow(0x2c2748));
    }
    room.plant(8, floor + 2, Plant::Bush, 0x4fa878);
}

pub(super) fn loft(room: &mut Set<'_>) {
    let floor = room.floor;
    room.wall(
        0xa8604a,
        Wall {
            brick: true,
            ceiling: 0x4a4050,
            glare: 0.05,
            ..PLAIN
        },
    );
    room.ground(0x9a6a48, Ground::Planks);
    room.rect(0, 4, WIDTH, 2, 0x5a5468);
    for x in (6..WIDTH).step_by(22) {
        room.rect(x, 3, 3, 4, 0x7a7488);
    }
    room.window(
        8,
        9,
        34,
        19,
        Window {
            panes: 4,
            bar: Some(0.5),
            frame: 0x3a3a50,
            moon: true,
            ..WINDOW
        },
    );
    room.board(90, 7);
    let y = floor - 3;
    for x in [96, 111] {
        room.disc(x, y, 6, 6, 0x2a2a40);
        room.disc(x, y, 5, 5, 0x6a4438);
        room.set(x, y, STEEL);
    }
    let c = 0x4fd0b8;
    room.line((96, y), (101, y - 8), c, 1);
    room.line((101, y - 8), (109, y - 8), c, 1);
    room.line((109, y - 8), (103, y), c, 1);
    room.line((103, y), (96, y), c, 1);
    room.line((101, y - 8), (103, y), c, 1);
    room.line((109, y - 9), (111, y), c, 1);
    room.rect(99, y - 10, 5, 1, INK);
    room.rect(108, y - 11, 4, 1, INK);
    room.place(44, Pose::StandType);
    let y = room.desk(
        58,
        30,
        WOOD,
        Desk {
            height: 17,
            lift: true,
            ..DESK
        },
    );
    room.monitor(62, y, 20, 12);
    room.keyboard(60, y, 8);
    room.hot = (72, y - 7);
    room.desk_lamp(87, y, false, 0x3fb0a0);
    room.plant(14, floor + 3, Plant::Palm, 0x4fa060);
    room.rug(36, 30, 0x3f6a8a);
    room.crate_box(24, floor + 3, 12, 9, 0xc8965c);
}

pub(super) fn open(room: &mut Set<'_>) {
    let floor = room.floor;
    room.wall(
        0x7f93b8,
        Wall {
            ceiling: 0x8a94b8,
            glare: 0.4,
            ..PLAIN
        },
    );
    room.ground(0x5a6a90, Ground::Carpet(0x647498));
    room.board(4, 6);
    room.window(
        50,
        7,
        32,
        15,
        Window {
            panes: 3,
            blind: 0.35,
            ..WINDOW
        },
    );
    room.clock(113, 11);
    room.extra((88, floor - 3), someone(&ENGINEERS[9], Pose::Type, 4));
    room.rect(102, floor - 14, 14, 9, 0x3a4060);
    room.screen(
        103,
        floor - 13,
        12,
        7,
        if room.live { Act::Edit } else { Act::Passed },
    );
    room.rect(86, floor - 10, 34, 12, 0x6a7fb0);
    room.rect(86, floor - 10, 34, 1, 0xb0c4e8);
    room.rect(86, floor - 10, 1, 12, 0x9ab0d8);
    room.rect(104, floor - 10, 1, 12, 0x54689a);
    for (x, c) in [(90, 0xffd860), (96, 0xff9ab8), (109, 0x8ae0c0)] {
        room.rect(x, floor - 8, 4, 4, c);
    }
    room.chair(34, 0x3f9a78);
    room.place(41, Pose::FeetUp);
    let y = room.desk(
        52,
        31,
        0xd8c8a8,
        Desk {
            legs: Some(0x9aa4c4),
            ..DESK
        },
    );
    room.monitor(63, y, 17, 12);
    room.mug(56, y, 0xffd87a);
    room.hot = (71, y - 6);
    room.desk_lamp(83, y, false, 0x4c8ad0);
    room.rect(5, floor - 8, 24, 10, 0x8a94b8);
    room.rect(5, floor - 8, 24, 1, 0xc8d0e8);
    for i in 0..2 {
        room.rect(6 + i * 12, floor - 6, 10, 6, 0x9aa4c8);
        room.rect(10 + i * 12, floor - 4, 3, 1, 0x4c5478);
    }
    room.rect(8, floor - 13, 6, 5, 0xf0ead8);
    room.rect(9, floor - 12, 4, 1, 0x9a90a0);
    room.rect(9, floor - 10, 3, 1, 0x9a90a0);
    room.disc(22, floor - 11, 3, 2, 0x5aa85a);
    room.rect(20, floor - 10, 5, 2, 0xc8643c);
}

pub(super) fn green(room: &mut Set<'_>) {
    let (floor, tick) = (room.floor, room.tick);
    room.wall(
        0x4f8a7c,
        Wall {
            ceiling: 0x6a8a84,
            glare: 0.2,
            ..PLAIN
        },
    );
    room.ground(0xa8805c, Ground::Planks);
    room.window(
        4,
        6,
        68,
        19,
        Window {
            panes: 5,
            frame: 0xe0f0e4,
            sky: &[0x2a3a6a, 0x4a4a80, 0x7a5a88, 0xb87a80],
            moon: true,
            ..WINDOW
        },
    );
    room.hanging_plant(16, 4, 0x6cb060);
    room.hanging_plant(60, 3, 0x4fa078);
    room.board(82, 7);
    room.hanging_plant(117, 5, 0x8abf58);
    room.plant(9, floor + 3, Plant::Palm, 0x4fa05e);
    room.disc(33, floor - 3, 7, 6, 0xf08a5a);
    room.disc(31, floor - 6, 3, 2, 0xffb48a);
    room.place(28, Pose::Ball);
    let y = room.desk(
        45,
        38,
        0xe0b078,
        Desk {
            drawers: false,
            ..DESK
        },
    );
    room.monitor(49, y, 20, 13);
    room.keyboard(47, y, 8);
    room.hot = (59, y - 8);
    room.desk_lamp(78, y, false, 0x5a9a5e);
    room.rect(72, y - 4, 4, 4, 0xc8643c);
    room.disc(74, y - 6, 3, 2, 0x7ac060);
    room.rect(92, floor - 8, 26, 10, 0x8a5a40);
    room.rect(92, floor - 8, 26, 1, 0xc88a5c);
    room.rect(93, floor - 7, 24, 1, 0x3a2430);
    for i in 0..4 {
        let x = 96 + i * 6;
        room.line((x, floor - 8), (x, floor - 17 + i % 2 * 3), 0x4f9a5e, 1);
        room.disc(x, floor - 14 + i % 2 * 3, 2, 3, 0x6cb060);
        room.rect(x + 1, floor - 11, 2, 2, 0xe84a3e);
        room.set(x + 1, floor - 11, 0xffb0a0);
    }
    room.rect(97, floor - 4, 16, 3, 0xe8dcc0);
    if room.live {
        // A butterfly got in.
        let way = tick % 90;
        let (x, y) = (16 + way, 14 + wave(way as f32 / 5.0, 5.0));
        let wing = 1 + (tick >> 1) % 2;
        room.rect(x - wing, y - 1, wing, 2, glow(0xffe08a));
        room.rect(x + 1, y - 1, wing, 2, glow(0xffe08a));
        room.set(x, y, glow(INK));
    }
}

pub(super) fn hwlab(room: &mut Set<'_>) {
    let (floor, tick) = (room.floor, room.tick);
    room.wall(
        0x5f7a94,
        Wall {
            ceiling: 0x4a5a74,
            glare: 0.2,
            ..PLAIN
        },
    );
    room.ground(0x5c6478, Ground::Checks(0x545c70));
    room.rect(4, 7, 34, 17, 0xe0b070);
    room.rect(4, 7, 34, 1, 0xffe0a8);
    room.rect(4, 24, 34, 1, 0x8a5a3c);
    for y in (9..24).step_by(3) {
        for x in (6..37).step_by(3) {
            room.set(x, y, 0xb88448);
        }
    }
    room.rect(8, 10, 2, 9, 0xe0483c);
    room.rect(6, 9, 6, 2, STEEL);
    room.rect(16, 9, 1, 11, 0x3f8fd0);
    room.rect(15, 9, 3, 4, STEEL);
    room.rect(21, 11, 9, 2, STEEL);
    room.rect(21, 13, 9, 1, DARK_STEEL);
    room.rect(19, 10, 3, 5, 0xffb040);
    room.disc(34, 14, 2, 3, STEEL);
    room.disc(34, 14, 0, 1, 0xe0b070);
    room.rect(8, 21, 24, 2, 0x4c5478);
    for i in 0..6 {
        room.rect(
            9 + i * 4,
            20,
            2,
            2,
            [0xe0483c, 0xffd060, 0x5fc878][(i % 3) as usize],
        );
    }
    room.board(90, 6);
    room.place(40, Pose::Solder);
    room.shadow(54, 42);
    let y = floor - 12;
    room.rect(53, y, 44, 1, 0xffe0b0);
    room.rect(53, y + 1, 44, 2, 0xc8965c);
    room.rect(53, y + 3, 44, 1, 0x5a3a30);
    room.rect(55, y + 4, 3, floor - y - 2, 0x8a94b8);
    room.rect(92, y + 4, 3, floor - y - 2, 0x8a94b8);
    room.rect(55, floor - 3, 40, 2, 0x6a7498);
    room.crate_box(60, floor - 3, 12, 6, 0x4c8ad0);
    room.rect(76, floor - 7, 12, 4, 0xe0483c);
    room.rect(80, floor - 8, 4, 1, 0xf0f0f4);
    let up = if room.live { (tick >> 3) % 2 } else { 1 };
    let blink = room.live && tick % 30 > 2;
    room.rect(70, y - 3, 3, 3, DARK_STEEL);
    room.rect(78, y - 3, 3, 3, DARK_STEEL);
    room.boxed(68, y - 12, 15, 9, 0xe0e6f2);
    room.rect(71, y - 10, 9, 4, 0x203860);
    room.rect(72, y - 9, 7, 1, glow(0x5fd8ff));
    room.rect(72, y - 7, 4, 1, glow(0x5fe08a));
    room.boxed(70, y - 23 + up, 11, 9, 0xf0f4fa);
    room.rect(72, y - 20 + up, 7, 4, 0x1c2848);
    room.rect(
        73,
        y - 19 + up,
        2,
        2,
        glow(if blink { 0x6affd8 } else { 0x1c2848 }),
    );
    room.rect(
        77,
        y - 19 + up,
        2,
        2,
        glow(if blink { 0x6affd8 } else { 0x1c2848 }),
    );
    room.rect(75, y - 26 + up, 1, 3, DARK_STEEL);
    room.rect(
        74,
        y - 27 + up,
        3,
        2,
        glow(if (tick >> 3) % 2 == 1 {
            0xff5f5f
        } else {
            0xffb040
        }),
    );
    room.line(
        (83, y - 10),
        (88, y - 6 - (if room.live { (tick >> 2) % 3 } else { 0 })),
        STEEL,
        2,
    );
    room.rect(
        88,
        y - 7 - (if room.live { (tick >> 2) % 3 } else { 0 }),
        3,
        3,
        0xffb040,
    );
    room.hot = (76, y - 8);
    if room.live {
        room.desk_lamp(60, y, true, 0xffb040);
        let k = tick % 12;
        if k < 8 {
            for i in 0..7 {
                let angle = (noise(tick * 5 + i) % 100) as f32 / 16.0;
                let far = (2 + k % 5) as f32;
                let spark = if i % 2 == 1 { 0xfff4c0 } else { 0xffb050 };
                let up = wave(angle, far).abs();
                room.set(66 + wave(angle + QUARTER, far), y - 4 - up, glow(spark));
            }
            room.light(Light::round((66, y - 4), (22, 18), [0.9, 0.95, 1.1], 0.8));
        }
    }
    room.crate_box(103, floor + 3, 14, 10, 0xc8965c);
    room.shelf((4, floor - 7), (28, 9), 9, 0x6a7498);
}

pub(super) fn kitchen(room: &mut Set<'_>) {
    let (floor, tick) = (room.floor, room.tick);
    room.wall(
        0xe0a878,
        Wall {
            ceiling: 0x8a7a78,
            glare: 0.25,
            ..PLAIN
        },
    );
    room.ground(0xc8b8a0, Ground::Checks(0x9a7a68));
    room.rect(0, floor - 19, WIDTH, 8, 0x4fa8a0);
    for y in (floor - 19..floor - 11).step_by(4) {
        room.rect(0, y, WIDTH, 1, 0x7fd0c4);
    }
    for x in (0..WIDTH).step_by(5) {
        room.rect(x, floor - 19, 1, 8, 0x7fd0c4);
    }
    room.board(5, 5);
    room.rect(0, floor - 11, WIDTH, 2, 0xf0e0c8);
    room.rect(0, floor - 11, WIDTH, 1, 0xffffff);
    room.rect(0, floor - 9, WIDTH, 9, 0x3f6a78);
    for x in (2..WIDTH).step_by(17) {
        room.rect(x, floor - 7, 14, 6, 0x4c7c8a);
        room.rect(x + 6, floor - 6, 3, 1, 0xf0d090);
    }
    room.boxed(100, floor - 25, 15, 14, 0x3a3f58);
    room.rect(102, floor - 23, 11, 3, room.while_live(0x7fe0ff));
    room.rect(106, floor - 19, 4, 3, DARK_STEEL);
    room.rect(106, floor - 15, 4, 4, 0xf0ead8);
    let s = (tick >> 1) % 12;
    if room.live && s < 8 {
        room.rect(107, floor - 16, 1, 2, 0x6b3b2a);
    }
    if room.live {
        for i in 0..3 {
            room.set(107 + i, floor - 27 - (tick + i * 5) % 7, 0xe8e0f0);
        }
    }
    room.rect(99, floor - 12, 17, 1, INK);
    room.rect(4, floor - 15, 7, 4, 0xe0483c);
    room.rect(5, floor - 17, 2, 2, 0xe8c898);
    room.rect(8, floor - 17, 2, 2, 0xe8c898);
    room.disc(20, floor - 13, 3, 1, 0x7fb0d8);
    room.disc(20, floor - 15, 2, 1, 0x9ae070);
    room.place(38, Pose::Stool);
    room.shadow(50, 46);
    let y = floor - 16;
    room.rect(49, y, 46, 1, 0xffe4b8);
    room.rect(49, y + 1, 46, 2, 0xd89a5c);
    room.rect(49, y + 3, 46, 1, 0x6a3a2c);
    room.rect(52, y + 4, 41, floor - y - 2, 0xb86a4a);
    for x in (55..92).step_by(6) {
        room.rect(x, y + 4, 1, floor - y - 2, 0x8a4a38);
    }
    room.rect(40, floor - 11, 11, 2, 0xe0483c);
    room.rect(44, floor - 9, 2, 11, STEEL);
    room.rect(40, floor + 1, 10, 1, STEEL);
    room.laptop(54, y);
    room.hot = (62, y - 5);
    room.mug(73, y, 0xf0a08a);
    room.disc(86, y - 2, 5, 1, 0x7fb0d8);
    room.disc(83, y - 4, 1, 1, 0xf0604f);
    room.disc(86, y - 5, 2, 2, 0xffb040);
    room.disc(89, y - 4, 1, 1, 0x7ac060);
    room.pendant(60, 6, 0xe0483c, 0.75);
    room.pendant(82, 6, 0xe0483c, 0.45);
}

pub(super) fn game(room: &mut Set<'_>) {
    let (floor, tick) = (room.floor, room.tick);
    room.wall(
        0x5a4a98,
        Wall {
            low: Some((8, 0x4a3c84)),
            ceiling: 0x3a3468,
            glare: 0.12,
            ..PLAIN
        },
    );
    room.ground(0x4c3f7a, Ground::Planks);
    for x in 0..WIDTH {
        for y in floor + 1..room.height {
            let k = noise(x * 31 + y * 7) % 27;
            if k < 3 {
                room.set(x, y, [0xff5fa8, 0x5fd8ff, 0xffd27a][k as usize]);
            }
        }
    }
    room.board(5, 6);
    cabinet(room, 74, 0xd8483c);
    let step = (tick >> 3) % 3;
    for i in 0..3 {
        for (row, alien) in (0..).zip([0xff8fb0, 0x7ff0a8]) {
            let (x, y) = (77 + i * 4 + step % 2, floor - 22 + row * 3);
            room.rect(x, y, 3, 2, glow(alien));
        }
    }
    let ship = 76 + (tick >> 2) % 9;
    room.rect(ship, floor - 13, 4, 1, glow(0x8ab8ff));
    room.rect(ship + 1, floor - 14 - tick % 8, 1, 2, glow(0xffffff));
    cabinet(room, 97, 0x3f8fd0);
    let way = (tick >> 1) % 18;
    let ball = way.min(18 - way);
    let top = floor - 23;
    room.rect(99, top + 2 + (ball >> 1), 1, 4, glow(0xffffff));
    room.rect(111, top + 5 - (ball >> 2), 1, 4, glow(0xffffff));
    for net in (0..11).step_by(2) {
        room.set(105, top + net, glow(0x3a4a8a));
    }
    room.rect(101 + ball, top + 2 + way % 7, 2, 2, glow(0xffd27a));
    room.beanbag(31, 0xffa040);
    room.place(41, Pose::Beanbag);
    room.hot = (60, floor - 8);
    room.shadow(58, 12);
    room.rect(58, floor - 4, 13, 1, 0xe0b078);
    room.rect(58, floor - 3, 13, 1, 0x8a5a3c);
    room.rect(59, floor - 2, 2, 5, 0x8a5a3c);
    room.rect(68, floor - 2, 2, 5, 0x8a5a3c);
    room.desk_lamp(65, floor - 4, false, 0x7a6ae8);
    room.mug(60, floor - 4, 0x7fe0ff);
    room.rect(52, 7, 18, 12, 0x2a2440);
    room.rect(53, 8, 16, 10, 0x3a3470);
    room.rect(55, 10, 4, 6, 0xffd860);
    room.rect(61, 11, 6, 1, 0xf0f0f8);
    room.rect(61, 13, 4, 1, 0xb0a8e0);
    room.rect(61, 15, 5, 1, 0xb0a8e0);
}

/// An arcade cabinet with an empty screen.
fn cabinet(room: &mut Set<'_>, x: i32, color: Rgb) {
    let y = room.floor - 31;
    room.shadow(x, 19);
    room.rect(x, y, 18, 33, color);
    room.rect(x, y, 18, 1, lit(color, 0.4));
    room.rect(x + 16, y, 2, 33, shaded(color, 0.4));
    room.rect(x + 1, y + 1, 15, 5, glow(lit(color, 0.55)));
    room.rect(x + 3, y + 3, 10, 1, glow(shaded(color, 0.3)));
    room.rect(x + 2, y + 8, 13, 11, glow(0x0e1230));
    room.rect(x - 1, y + 20, 19, 4, shaded(color, 0.2));
    room.rect(x - 1, y + 20, 19, 1, lit(color, 0.3));
    room.rect(x + 3, y + 18, 1, 3, 0xe8ecf8);
    room.rect(x + 2, y + 17, 3, 2, 0xff5f5f);
    room.rect(x + 9, y + 21, 2, 1, 0xffd27a);
    room.rect(x + 12, y + 21, 2, 1, 0x7ff0c8);
    room.rect(x + 5, y + 26, 7, 4, shaded(color, 0.5));
    let power = room.power(0.5, 0.35);
    room.light(Light::round(
        (x + 8, y + 15),
        (26, 22),
        [0.7, 0.6, 1.0],
        power,
    ));
}

pub(super) fn meeting(room: &mut Set<'_>) {
    let (floor, tick) = (room.floor, room.tick);
    room.wall(
        0x6a86a4,
        Wall {
            low: Some((8, 0x54708e)),
            ceiling: 0x7a88a8,
            glare: 0.35,
            ..PLAIN
        },
    );
    room.ground(0x6a5a78, Ground::Carpet(0x74648a));
    // The architecture on the wall display, with requests on their way.
    const SERVICES: [(i32, i32, Rgb); 5] = [
        (56, 8, 0x5fc878),
        (70, 7, 0xffc84c),
        (83, 10, 0x7fb0ff),
        (63, 18, 0xff8fb0),
        (78, 19, 0x5fd8d0),
    ];
    room.rect(51, 5, 46, 23, 0x22263e);
    room.rect(52, 6, 44, 21, glow(0x1a2850));
    for (from, to) in [(0, 1), (1, 2), (0, 3), (1, 4), (3, 4), (2, 4)] {
        let (a, b) = (SERVICES[from], SERVICES[to]);
        room.line((a.0 + 4, a.1 + 2), (b.0 + 4, b.1 + 2), glow(0x5a78c8), 1);
        let way = (tick as f32 / 14.0 + from as f32 * 0.3).fract();
        let along = |from: i32, to: i32| from + ((to - from) as f32 * way).round() as i32;
        room.set(along(a.0, b.0) + 4, along(a.1, b.1) + 2, glow(0xffffff));
    }
    for (x, y, color) in SERVICES {
        room.rect(x, y, 9, 5, glow(color));
        room.rect(x + 2, y + 2, 5, 1, glow(0x1a2850));
    }
    let power = room.power(0.55, 0.35);
    room.light(Light::round((73, 18), (50, 28), [0.45, 0.6, 1.0], power));
    room.hot = (87, 16);
    room.board(3, 6);
    room.rect(4, floor - 7, 25, 9, 0x8a5a44);
    room.rect(4, floor - 7, 25, 1, 0xc88a64);
    room.rect(16, floor - 6, 1, 8, 0x5a3a34);
    room.rect(7, floor - 10, 9, 3, 0xd0567e);
    room.rect(8, floor - 12, 7, 2, 0x3f8fb0);
    room.disc(23, floor - 10, 3, 2, 0x5aa868);
    room.rect(21, floor - 9, 5, 2, 0xe8e4dc);
    room.place(35, Pose::Point);
    room.chair(104, 0x3f5a8a);
    room.extra(
        (102, floor + 3),
        Person {
            flip: true,
            mug: Some(0x7fe0ff),
            ..someone(&ENGINEERS[3], Pose::SipSeated, 9)
        },
    );
    room.shadow(58, 42);
    let y = floor - 9;
    room.rect(57, y, 44, 1, 0xf0dcb8);
    room.rect(57, y + 1, 44, 2, 0xb8845c);
    room.rect(57, y + 3, 44, 1, 0x5a3a34);
    room.rect(63, y + 4, 3, floor - y - 1, 0x8a94b8);
    room.rect(91, y + 4, 3, floor - y - 1, 0x8a94b8);
    room.laptop(68, y);
    room.mug(60, y, 0xffd87a);
    room.rect(88, y - 1, 8, 1, 0xffffff);
    room.rect(90, y - 2, 7, 1, 0xd8dcf0);
}

pub(super) fn lounge(room: &mut Set<'_>) {
    let floor = room.floor;
    room.wall(
        0x3f6a80,
        Wall {
            ceiling: 0x4a5470,
            glare: 0.08,
            stripes: 9,
            ..PLAIN
        },
    );
    room.ground(0x8a5a44, Ground::Planks);
    room.shelf((4, 6), (30, floor - 6), 10, 0x9a6240);
    room.board(90, 6);
    {
        let (x, y) = room.frame(72, 7, 14, 16);
        let (w, h) = (12, 14);
        room.rect(x, y, w, h, 0xf2c890);
        room.disc(x + 6, y + 5, 3, 3, 0xe0644c);
        room.rect(x, y + 9, w, 5, 0x3f8a8a);
        room.rect(x + 2, y + 8, 4, 2, 0x2f6a7a);
    };
    room.sofa(42, 46, 0xd8604c);
    room.rect(75, floor - 12, 9, 8, 0xffd060);
    room.rect(75, floor - 12, 9, 1, 0xffe8a0);
    room.place(51, Pose::Sofa);
    room.hot = (71, floor - 10);
    room.rect(37, floor - 25, 2, 27, STEEL);
    room.rect(34, floor + 1, 8, 2, DARK_STEEL);
    room.rect(32, floor - 31, 12, 6, room.while_live(0xffd890));
    room.rect(33, floor - 31, 10, 1, room.while_live(0xfff4d0));
    room.rect(31, floor - 26, 14, 1, 0xe0a050);
    if room.live {
        let power = 0.8;
        room.light(Light::round(
            (38, floor - 26),
            (44, 34),
            [1.1, 0.8, 0.42],
            power,
        ));
    }
    room.shadow(95, 20);
    room.rect(94, floor - 5, 21, 2, 0xe0b078);
    room.rect(94, floor - 3, 21, 1, 0x8a5a3c);
    room.rect(96, floor - 2, 2, 5, 0x8a5a3c);
    room.rect(111, floor - 2, 2, 5, 0x8a5a3c);
    room.mug(97, floor - 5, 0xffd87a);
    room.rect(105, floor - 7, 8, 2, 0x3f8fb0);
    room.rect(106, floor - 8, 7, 1, 0xf0ead8);
    room.rug(44, 46, 0x3f8a8a);
}

pub(super) fn server(room: &mut Set<'_>) {
    let floor = room.floor;
    room.wall(
        0x38527c,
        Wall {
            panels: 20,
            ceiling: 0x2c3a5c,
            glare: 0.06,
            ..PLAIN
        },
    );
    room.ground(0x46587e, Ground::Checks(0x3e4e72));
    for i in 0..4 {
        room.line(
            (2 + i * 3, 4 + i),
            (60 + i * 4, 6 + i % 2),
            [0xe0644c, 0xe2a63c, 0x52c8c0, 0x8a6ad8][i as usize],
            1,
        );
    }
    room.rack(3, 17, 32);
    room.rack(22, 17, 32);
    room.rack(99, 18, 32);
    room.board(69, 6);
    room.line((66, floor - 6), (99, floor - 12), 0xffd27a, 1);
    room.line((40, floor), (50, floor + 1), 0xffd27a, 1);
    room.crate_box(76, floor + 3, 15, 8, 0x4c5a80);
    room.desk_lamp(87, floor - 5, false, 0x52c8c0);
    room.mug(78, floor - 5, 0xffd87a);
    room.place(47, Pose::Floor);
    room.hot = (108, floor - 14);
    for x in (2..WIDTH).step_by(24) {
        room.rect(x, floor + 1, 8, 1, glow(0x5fd8ff));
    }
}
