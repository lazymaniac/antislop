//! The people of the building: who works here and what they wear.

use super::pixmap::Rgb;

/// A head in three-quarter view, 14 columns wide, from the hair down to the
/// chin. Letters: `h` hair, `H` and `i` its dark and light parts, `s` skin,
/// `S` and `l` its dark and light parts, `b` a cheek, `B` a brow, `e` an eye,
/// `m` the mouth, `c` a hat, `C` and `n` its dark and light parts, `g` the
/// frame of glasses, `w` and `G` their glass, `k` a dark screen or strap.
pub(super) type Head = &'static [&'static str];

/// Hair that has not met a comb this week.
const MESSY: Head = &[
    "...h..hh.h....",
    "..hhhihhhhhh..",
    ".hhihhhhhhhhh.",
    "hhihhhhhhhhhhh",
    ".hhhhhhhhhhhh.",
    "hhhhhshhsshhs.",
    "hhhhsBBssBBhs.",
    ".hhsssssssss..",
    ".SssssessseS..",
    ".SssssessseSs.",
    "..ssbbsssssb..",
    "..SssssmmmsS..",
    "..SSssssssSS..",
    "....SSssSS....",
];
/// Bald on top, a grey beard and small glasses.
const GREYBEARD: Head = &[
    "....ssssss....",
    "..sslllssssss.",
    ".ssllsssssssss",
    ".sssssssssssss",
    ".hssssssssssss",
    "hhsssBBsssBBs.",
    "hhsssssssssss.",
    ".hsssgwegsgweg",
    ".hssssweesswe.",
    ".hhsbssssssb..",
    ".hhhhhhhhhhhh.",
    ".hhhhhmmmhhhh.",
    "..hhihhhhihhh.",
    "...hhihhihhh..",
    "....hhhhhhh...",
    ".....hhhhh....",
];
const MOHAWK: Head = &[
    ".....hhh......",
    "....hihhhh....",
    "....hihhhhh...",
    "...hhihhhhhh..",
    "...hhhhhhhhh..",
    "..Shhhhhhhss..",
    ".SssshhhssssS.",
    ".SsssBBssBBss.",
    ".cSssssssssss.",
    ".SssssessseS..",
    ".cssssesssess.",
    "..sssssssssb..",
    "..SssssmmmsS..",
    "..SSssssssSS..",
    "....SSssSS....",
];
const HIJAB: Head = &[
    "....cccccc....",
    "..ccnncccccc..",
    ".ccncccccccccc",
    ".cncccccccccc.",
    ".cccccccCCccc.",
    "ccccCsssssscc.",
    "cccCssBBssBBc.",
    "cccCsssssssss.",
    "cccCsssessses.",
    "cccCsssesssesC",
    ".ccCsbbsssssbc",
    ".cccCsssmmmsc.",
    ".ccccCSssssCc.",
    "..ccccCCCCcc..",
    "..cncccccccc..",
];
/// A beanie and a full beard.
const BEANIE: Head = &[
    "......nn......",
    "....cccccc....",
    "..cccnnccccc..",
    ".ccnncccccccc.",
    ".cccccccccccc.",
    ".CCCCCCCCCCCC.",
    ".hhssBBssBBss.",
    ".hhsssssssss..",
    ".hhsssesssess.",
    ".hhhssesssesss",
    ".hhhbbsssssbh.",
    ".hhhhhhhhhhhh.",
    ".hihhhmmmhhhh.",
    "..hihhhhhhhh..",
    "...hhhhhhhh...",
    "....hhhhhh....",
];
/// Long hair and cat-ear headphones.
const CAT_EARS: Head = &[
    "..n........n..",
    ".ncn......ncn.",
    ".nccnnnnnnccn.",
    ".nhhhhhhhhhhn.",
    "hhhiihhhhhhhh.",
    "hhihhhhhhhhhhh",
    "hhhhhhhhhhhhhh",
    "hhhhhssshhsshh",
    "hhhhsBBssBBshh",
    "cchhsssssssshh",
    "ncchssessseshh",
    "ncchssesssessh",
    "hhhsbbsssssbhh",
    "hhhSssssmmsShh",
    "hihhSSssssShhh",
    "hihh.SSssS.hh.",
];
const DREADS: Head = &[
    "....hhhhhh....",
    "..hhihhihhhh..",
    ".hhihhihhihhh.",
    "hhhhihhihhhhhh",
    "hihhhhhhhhhhhh",
    "hhHhhsshhssshh",
    "hHhhsBBssBBshh",
    "hhHhssssssssh.",
    "hHhsssesssessh",
    "hhHsssesssess.",
    "hHhsbbsssssb..",
    "hhHSssssmmmS..",
    "HhhSSssssSSS..",
    "nn..SSssSS....",
];
/// A straight fringe and large ears.
const FRINGE: Head = &[
    "...hhhhhhhh...",
    "..hiihhhhhhhh.",
    ".hihhhhhhhhhhh",
    ".hhhhhhhhhhhhh",
    ".hhhhhsshhhhh.",
    ".hhsssssssssh.",
    "sshssBBssBBs..",
    "sSssssssssss..",
    "sSssssesssess.",
    ".sssssesssesss",
    "..ssbbsssssb..",
    "..Ssssmmmmss..",
    "..SSssssssSS..",
    "....SSssSS....",
];
/// A ponytail under a headband.
const HEADBAND: Head = &[
    "....hhhhhhh...",
    "..hhihhhhhhh..",
    "hhhihhhhhhhhh.",
    "hhhhhhhhhhhhh.",
    "hhcccccccccccc",
    "hh.hsssssssss.",
    "hhhssBBssBBss.",
    "hhhssssssssss.",
    "Hh.sssesssess.",
    "hh.sssesssesss",
    "hh.sbbsssssb..",
    "Hh.SsssmmmsS..",
    ".h.SSssssSSS..",
    "....SSssSS....",
];
/// A cap worn backwards and a goatee.
const CAP_BACKWARDS: Head = &[
    "....cccccc....",
    "..ccnncccccc..",
    ".ccncccccccccc",
    "cccccccccccccc",
    "cCCCCCCCCCCCC.",
    "cchssssssssss.",
    ".hhssBBssBBss.",
    ".hssssssssss..",
    ".SssssesssesS.",
    ".SssssesssesSs",
    "..ssbssssssb..",
    "..Sshhhhhhhs..",
    "..SShsmmshSS..",
    "....SSssSS....",
];
/// Short hair and a headset.
const HEADSET: Head = &[
    "....hhhhhhh...",
    "..hhnnhhhhhhh.",
    ".hhnnhhhhhhhhh",
    "hhnnhhhhhhhhhh",
    "hhnhhhhhhhhhhh",
    "hhhhhhssshhhhh",
    "hhhhssBBssBBhh",
    "hhhsssssssss.h",
    "kkhssssesssesh",
    "kkhssssesssesS",
    "khhhsbbssssbh.",
    ".khhSsssccss..",
    "..kkkkSsssSS..",
    "....SSssSS....",
];
/// A bun on top and round glasses.
const TOP_KNOT: Head = &[
    "..hhhh........",
    ".hhiihh.......",
    ".hihhhhhhhhh..",
    "..hhhihhhhhhh.",
    ".hhhihhhhhhhhh",
    "hhhhhhhhhhhhh.",
    "hhhhhsssshhhs.",
    ".hhssssssssss.",
    ".hssggggggggg.",
    ".SssgwegsgwegS",
    ".Ssssweesswes.",
    "..sbbsssssbb..",
    "..Sssssmmmss..",
    "..SSsssssSSS..",
    "....SSssSS....",
];
/// A neat parting, glasses and a small moustache.
const SIDE_PARTING: Head = &[
    "...hhhhhhhh...",
    "..hhhhhhhhhhh.",
    ".hhhhHhhiihhh.",
    ".hhhHhiihhhhhh",
    ".hhHhhhhhhhhh.",
    ".hhhsssssssss.",
    ".hssssssssss..",
    ".hssggggggggg.",
    ".SssgwegsgwegS",
    ".Sssswesswess.",
    "..ssssssssss..",
    "..SssshhhhsS..",
    "..SSsssmmsSS..",
    "....SSssSS....",
];
/// Spiky hair behind lab goggles.
const GOGGLES: Head = &[
    "..h.h..h..h...",
    ".hh.hhhhh.hhh.",
    "hhhhhhhhhhhhh.",
    ".cccccccccccc.",
    "hnGGGncnGGGnc.",
    "hnGwGncnGwGn..",
    ".nnnnncnnnnn..",
    ".hhssBBssBBs..",
    ".hssssssssss..",
    ".SssssesssesS.",
    ".Sssssesssess.",
    "..ssbbsssssb..",
    "..SssssmmmsS..",
    "..SSssssssSS..",
    "....SSssSS....",
];
/// A hood, and green lines in the dark glasses.
const HOOD: Head = &[
    "....cccccc....",
    "..cccccccccc..",
    ".cccnccccccccc",
    ".ccncccCCCcccc",
    "cccccCCCCCCccc",
    "ccccCCssssssCc",
    "cccCCssssssssC",
    "cccCkkkkkkkkkC",
    "cccCkgGkkkgGk.",
    "cccCskkkskkks.",
    ".ccCssssssss..",
    ".cccCsssmmms..",
    "..cccCSsssS...",
    "...ccCCCCC....",
];
/// Long hair and reading glasses.
const BOB_CUT: Head = &[
    "....hhhhhhh...",
    "..hhiihhhhhhh.",
    ".hhihhhhhhhhhh",
    "hhihhhhhhhhhh.",
    "hhhhhhhsshhhh.",
    "hhhhsssssssshh",
    "hhhssssssssshh",
    "hHhsggggggggsh",
    "hHhsgwegsgwegh",
    "hhHssweessweh.",
    "hhHsbbssssbbh.",
    "hHhhSsssmmss..",
    "hhHhSSsssSS...",
    "hHhh.SSSS.hh..",
];
/// Curly hair and golden glasses.
const CURLS: Head = &[
    "...hhhhhhhh...",
    ".hhhihhihhhhh.",
    "hhihhihhihhhhh",
    "hhhhihhihhhhhh",
    "hihhhhhhhhhhhh",
    "hhhHhsssshhhhh",
    "hhHssssssssshh",
    "hhHssssssssshh",
    "hhssggggggggg.",
    ".SssgwegsgwegS",
    ".Sssswesswess.",
    "..sbbsssssbb..",
    "..SssssmmmsS..",
    "..SSssssssSS..",
    "....SSssSS....",
];
const CAP: Head = &[
    "....cccccc....",
    "..ccnncccccc..",
    ".ccccccccccccc",
    ".CCCCCCCCCCCCC",
    ".hhsssssssss..",
    ".hhssBBssBBs..",
    ".hssssssssss..",
    ".SssssesssesS.",
    ".Sssssesssess.",
    "..sbbssssssb..",
    "..SssssmmmsS..",
    "..SSsssssSSS..",
    "....SSssSS....",
];

/// What somebody wears above the waist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Outfit {
    Blazer { shirt: Rgb, badge: Option<Rgb> },
    Cardigan { shirt: Rgb },
    Denim { shirt: Rgb },
    Flannel,
    Hawaii,
    Hoodie { cord: Rgb },
    LabCoat { shirt: Rgb },
    Scarf { scarf: Rgb },
    Shirt { tie: Rgb, badge: Rgb },
    Suspenders { strap: Rgb },
    Sweater { stripe: Rgb },
    Tee { logo: Option<Rgb> },
    TrackSuit { stripe: Rgb },
    Turtleneck,
    Vest { shirt: Rgb, tie: Rgb },
}

impl Outfit {
    pub(super) fn bares_arms(self) -> bool {
        matches!(
            self,
            Self::Tee { .. } | Self::Hawaii | Self::Suspenders { .. }
        )
    }
}

/// One person, the same in every room and pose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Look {
    pub(super) head: Head,
    pub(super) hair: Rgb,
    pub(super) skin: Rgb,
    /// The hat, scarf or band on the head, and its light part.
    pub(super) hat: Rgb,
    pub(super) hat_light: Rgb,
    pub(super) glasses: Rgb,
    pub(super) glass: Rgb,
    pub(super) lens: Rgb,
    pub(super) strap: Rgb,
    pub(super) headphones: Option<Rgb>,
    pub(super) outfit: Outfit,
    pub(super) top: Rgb,
    pub(super) pants: Rgb,
    pub(super) shoes: Rgb,
    pub(super) wide: bool,
}

const SOMEBODY: Look = Look {
    head: MESSY,
    hair: 0x3a2430,
    skin: 0xf0c09a,
    hat: 0x888888,
    hat_light: 0xb8b8b8,
    glasses: 0x2a2a3c,
    glass: 0xbfe8f4,
    lens: 0xfdf4ec,
    strap: 0x22223a,
    headphones: None,
    outfit: Outfit::Flannel,
    top: 0x3f7fb8,
    pants: 0x3a3f6a,
    shoes: 0x2a2238,
    wide: false,
};

pub(super) const LEAD: Look = Look {
    head: HEADSET,
    hair: 0x3a3048,
    hat: 0xc8485a,
    hat_light: 0xd8d4e8,
    strap: 0x2a2a3c,
    outfit: Outfit::Turtleneck,
    top: 0x2f6a7a,
    pants: 0x3a3a58,
    shoes: 0x8a4a3c,
    ..SOMEBODY
};
pub(super) const PROJECT_MANAGER: Look = Look {
    head: TOP_KNOT,
    hair: 0x7a3f2a,
    skin: 0xf6cda6,
    glasses: 0x3a3450,
    outfit: Outfit::Blazer {
        shirt: 0xf4efe6,
        badge: Some(0x52c8c0),
    },
    top: 0x7a58b8,
    pants: 0x3a3458,
    ..SOMEBODY
};
pub(super) const QUALITY: Look = Look {
    head: SIDE_PARTING,
    hair: 0x4a3428,
    skin: 0xe8b088,
    glasses: 0x2a2a44,
    outfit: Outfit::Vest {
        shirt: 0xf0ece0,
        tie: 0xe2a63c,
    },
    top: 0x3f7a68,
    pants: 0x6a5a48,
    ..SOMEBODY
};
pub(super) const TESTER: Look = Look {
    head: GOGGLES,
    hair: 0xe8a848,
    skin: 0xfadcc0,
    hat: 0x5a4a3c,
    hat_light: 0xb8c0d0,
    glass: 0x7fe0e8,
    lens: 0xffffff,
    outfit: Outfit::LabCoat { shirt: 0xe0644c },
    top: 0xf2f2f6,
    pants: 0x3f4a78,
    ..SOMEBODY
};
pub(super) const SECURITY: Look = Look {
    head: HOOD,
    hair: 0x2a2636,
    skin: 0xd8a07a,
    hat: 0x2c3048,
    hat_light: 0x4a5078,
    glasses: 0x3fe08a,
    glass: 0xa8ffd0,
    strap: 0x0e1020,
    outfit: Outfit::Hoodie { cord: 0x3fe08a },
    top: 0x2c3048,
    pants: 0x23263c,
    ..SOMEBODY
};
pub(super) const WRITER: Look = Look {
    head: BOB_CUT,
    hair: 0xa84a34,
    skin: 0xfadcc0,
    glasses: 0x5a3a3a,
    outfit: Outfit::Scarf { scarf: 0x3f8a7a },
    top: 0xd8a45c,
    pants: 0x4a3a4e,
    ..SOMEBODY
};
pub(super) const REVIEWER: Look = Look {
    head: CURLS,
    hair: 0x33202c,
    skin: 0x8f5a3a,
    glasses: 0xe2b450,
    lens: 0xe0d2ca,
    outfit: Outfit::Blazer {
        shirt: 0xf6f0e0,
        badge: None,
    },
    top: 0xd8902e,
    pants: 0x3a3458,
    ..SOMEBODY
};
pub(super) const CLEANER: Look = Look {
    head: CAP,
    hair: 0x8a8a98,
    skin: 0xe8b088,
    hat: 0x3f8fb8,
    hat_light: 0x8ad0f0,
    outfit: Outfit::Tee { logo: None },
    top: 0x3f8fb8,
    pants: 0x3a4a6a,
    ..SOMEBODY
};

/// The engineers. No two of them could be taken for one another.
pub(super) const ENGINEERS: [Look; 10] = [
    Look {
        head: MESSY,
        hair: 0x5a3526,
        headphones: Some(0xf08a3c),
        outfit: Outfit::Hoodie { cord: 0xffffff },
        ..SOMEBODY
    },
    Look {
        head: MOHAWK,
        hair: 0xe84a8a,
        skin: 0xf2c8a8,
        hat: 0xffe080,
        outfit: Outfit::Denim { shirt: 0x1e1e2c },
        top: 0x4a6a9a,
        pants: 0x2a2a3c,
        shoes: 0x8a2a3a,
        ..SOMEBODY
    },
    Look {
        head: FRINGE,
        hair: 0x3a2a22,
        skin: 0xf2c49c,
        outfit: Outfit::Shirt {
            tie: 0x3f8fd0,
            badge: 0xffc83c,
        },
        top: 0xdfe8f2,
        pants: 0x3a3f5a,
        ..SOMEBODY
    },
    Look {
        head: DREADS,
        hair: 0x3a2430,
        skin: 0x7a4a34,
        hat_light: 0xffc83c,
        outfit: Outfit::Tee {
            logo: Some(0xd8433e),
        },
        top: 0xffc83c,
        pants: 0x3f6a5a,
        shoes: 0xf4f0ff,
        ..SOMEBODY
    },
    Look {
        head: HIJAB,
        skin: 0xd89a6a,
        hair: 0x2a2030,
        hat: 0x3f9a8a,
        hat_light: 0x7ad0b8,
        outfit: Outfit::Cardigan { shirt: 0x3f9a8a },
        top: 0xe8dcc8,
        pants: 0x5a4a6a,
        ..SOMEBODY
    },
    Look {
        head: CAT_EARS,
        hair: 0xf08ac0,
        skin: 0xfadcc0,
        hat: 0xb8a8ff,
        hat_light: 0x6a5ae0,
        outfit: Outfit::Sweater { stripe: 0xf4f0ff },
        top: 0x7a6ae8,
        pants: 0x3a3458,
        shoes: 0xf4f0ff,
        ..SOMEBODY
    },
    Look {
        head: GREYBEARD,
        hair: 0xc8ccd8,
        skin: 0xe8b088,
        glasses: 0x4a4a60,
        outfit: Outfit::Suspenders { strap: 0xb83a3a },
        top: 0xe8e4d8,
        pants: 0x4a5a78,
        wide: true,
        ..SOMEBODY
    },
    Look {
        head: HEADBAND,
        hair: 0x2a2028,
        skin: 0xc88a5c,
        hat: 0x52e0b0,
        outfit: Outfit::TrackSuit { stripe: 0xffffff },
        top: 0x2fa88a,
        pants: 0x2a3a4a,
        shoes: 0xff6a4a,
        ..SOMEBODY
    },
    Look {
        head: BEANIE,
        hair: 0xc2562e,
        skin: 0xf6cda6,
        hat: 0x3a5a7a,
        hat_light: 0x7aa0c0,
        outfit: Outfit::Flannel,
        top: 0xc23a34,
        pants: 0x3a4a6a,
        shoes: 0x8a5a34,
        wide: true,
        ..SOMEBODY
    },
    Look {
        head: CAP_BACKWARDS,
        hair: 0x5a3a28,
        skin: 0xd89a6a,
        hat: 0xe0644c,
        hat_light: 0xff9a80,
        outfit: Outfit::Hawaii,
        top: 0x3f9ab8,
        pants: 0xc8a878,
        shoes: 0xc8854a,
        ..SOMEBODY
    },
];
