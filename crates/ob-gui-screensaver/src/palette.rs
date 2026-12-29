//! Every colour of the screensaver. It is always dark, so it takes nothing from the GUI theme.

/// An opaque `0xRRGGBB` colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Colour(pub u32);

impl Colour {
    /// Red, green, blue and full alpha.
    #[must_use]
    pub const fn rgba(self) -> [u8; 4] {
        let [_, red, green, blue] = self.0.to_be_bytes();
        [red, green, blue, u8::MAX]
    }

    /// This colour covering `under` by `alpha` in 255.
    #[must_use]
    pub fn over(self, under: Self, alpha: u8) -> Self {
        let (top, bottom) = (self.rgba(), under.rgba());
        let mix = |at: usize| {
            let part = |of: &[u8; 4]| u32::from(of.get(at).copied().unwrap_or(0));
            let cover = u32::from(alpha);
            let sum = part(&top)
                .saturating_mul(cover)
                .saturating_add(part(&bottom).saturating_mul(255_u32.saturating_sub(cover)))
                .saturating_add(127);
            u8::try_from(sum / 255).unwrap_or(u8::MAX)
        };
        Self(u32::from_be_bytes([0, mix(0), mix(1), mix(2)]))
    }
}

pub const VOID: Colour = Colour(0x0000_0000);
pub const BLACK: Colour = Colour(0x000d_0f13);
pub const SKY: Colour = Colour(0x0014_161b);
pub const NEBULA_BLUE: Colour = Colour(0x001a_1e27);
pub const NEBULA_PLUM: Colour = Colour(0x0021_1d2b);
pub const DIM: Colour = Colour(0x003c_3f41);
pub const FAINT: Colour = Colour(0x005c_6164);
pub const GREY: Colour = Colour(0x0094_9799);
pub const WHITE: Colour = Colour(0x00df_e1e5);
pub const MUTED: Colour = Colour(0x007d_8286);
pub const BLUE: Colour = Colour(0x003f_7cbc);
pub const SKY_BLUE: Colour = Colour(0x0058_9df6);
pub const GREEN: Colour = Colour(0x0098_bd80);
pub const AMBER: Colour = Colour(0x00ff_c66d);
pub const ORANGE: Colour = Colour(0x00cc_7832);
pub const EMBER: Colour = Colour(0x007a_4524);
pub const RED: Colour = Colour(0x00ff_9a96);
pub const DARK_RED: Colour = Colour(0x00b5_504c);
pub const PURPLE: Colour = Colour(0x00c3_a6d8);
pub const PALE_PURPLE: Colour = Colour(0x00ec_dcf6);
pub const ICE: Colour = Colour(0x00bf_e3ee);
pub const DEEP_ICE: Colour = Colour(0x007f_b0c4);
pub const PURE_WHITE: Colour = Colour(0x00ff_ffff);
pub const ORBIT: Colour = Colour(0x0035_3b45);

macro_rules! shades {
    ($($value:literal),+) => {
        [$(Colour($value)),+]
    };
}

/// Hull tones of each race: main, second, dark, deepest, light and accent.
pub(crate) const TALLYBACKS: [Colour; 6] = shades!(
    0x00ea_d9ae,
    0x00b8_9b63,
    0x007d_6640,
    0x004a_3d29,
    0x00fb_f1d3,
    0x008a_4a3a
);
pub(crate) const WARDCLAWS: [Colour; 6] = shades!(
    0x00b4_e0da,
    0x005f_a89f,
    0x0037_706d,
    0x0021_474a,
    0x00e2_f7f3,
    0x00d9_b978
);
pub(crate) const WEAVERS: [Colour; 6] = shades!(
    0x00eb_cbe0,
    0x00b0_7fa3,
    0x0076_506f,
    0x0045_2f44,
    0x00fb_e9f5,
    0x005e_55a3
);
pub(crate) const HAULWHALES: [Colour; 6] = shades!(
    0x00cf_d9ea,
    0x0087_95b0,
    0x0056_6180,
    0x0034_3b52,
    0x00f1_f5fc,
    0x00a5_695a
);
pub(crate) const DRIFTERS: [Colour; 6] = shades!(
    0x00f5_d6c4,
    0x00cc_9478,
    0x008c_5f4e,
    0x0052_3a32,
    0x00ff_f0e6,
    0x00a8_557a
);
pub(crate) const QUILLWINGS: [Colour; 6] = shades!(
    0x00f6_f2e6,
    0x00c9_c3b2,
    0x008d_887b,
    0x0055_524a,
    0x00ff_ffff,
    0x00b5_834f
);
pub(crate) const STONEKIN: [Colour; 6] = shades!(
    0x00c9_cfa0,
    0x008b_9464,
    0x005b_6243,
    0x0036_3a2a,
    0x00e9_edc8,
    0x00c0_7a4a
);

/// A cargo pod's two colours on a Haulwhale mother ship.
pub(crate) const CARGO: [Colour; 2] = shades!(0x006f_8f7a, 0x00b8_9b63);
/// Glass on a mother ship.
pub(crate) const MOTHER_GLASS: Colour = Colour(0x002c_5685);

pub(crate) const ROCK: [Colour; 4] = shades!(0x00d8_cdb8, 0x00a8_9c88, 0x0076_6c5f, 0x0047_413a);
pub(crate) const DUST: [Colour; 2] = shades!(0x00a8_9c88, 0x0076_6c5f);

pub(crate) const NEBULA_STAR: Colour = Colour(0x00c9_def2);
pub(crate) const NEBULA_MID: [Colour; 2] = shades!(0x008f_b6dc, 0x0046_719c);
pub(crate) const NEBULA_HAZE: [Colour; 2] = shades!(0x00a9_9bd0, 0x005f_5690);
pub(crate) const NEBULA_ROSE: [Colour; 2] = shades!(0x00d9_a3bd, 0x0086_587a);

pub(crate) const SUN: [Colour; 5] = shades!(
    0x00cc_7832,
    0x00e8_923e,
    0x00ff_c66d,
    0x00ff_e2a6,
    0x00ff_f6df
);

pub(crate) const GIANT_BAND: [Colour; 4] =
    shades!(0x00e6_d6b4, 0x00c8_b48a, 0x008f_7f60, 0x0057_4d3d);
pub(crate) const GIANT_BELT: [Colour; 4] =
    shades!(0x00c9_a883, 0x00a5_835f, 0x0073_5a45, 0x0045_3731);
pub(crate) const GIANT_RING: [Colour; 2] = shades!(0x00c8_b48a, 0x008f_7f60);

pub(crate) const TWIN_CLOUD: [Colour; 4] =
    shades!(0x00df_eaf5, 0x00a9_c4e0, 0x006d_8db0, 0x003f_556f);
pub(crate) const TWIN_SEA: [Colour; 4] =
    shades!(0x0058_9df6, 0x003f_7cbc, 0x002c_5685, 0x001c_3450);
pub(crate) const TWIN_SAND: [Colour; 4] =
    shades!(0x00f5_d6c4, 0x00cc_9478, 0x008c_5f4e, 0x0052_3a32);
pub(crate) const TWIN_CLAY: [Colour; 4] =
    shades!(0x00e8_a58c, 0x00b5_6f58, 0x007d_4a3d, 0x0047_2c27);

pub(crate) const FORMAT_LILAC: [Colour; 4] =
    shades!(0x00d9_c6e6, 0x00b6_98cc, 0x0080_6495, 0x004a_3b5c);
pub(crate) const FORMAT_PALE: [Colour; 4] =
    shades!(0x00ec_e8f2, 0x00c4_bdd0, 0x008b_8499, 0x0052_4d5e);

pub(crate) const BEAM: [Colour; 3] = shades!(0x00ea_f7dc, 0x0098_bd80, 0x005d_7f4c);
pub(crate) const PULSAR_GLOW: Colour = Colour(0x007e_a868);
pub(crate) const PULSAR_CORE: [Colour; 4] =
    shades!(0x00ff_ffff, 0x00ff_ffff, 0x00ea_f7dc, 0x00cf_e6a8);

pub(crate) const CITY_LIT: [Colour; 4] =
    shades!(0x00ff_c66d, 0x00ff_c66d, 0x00ff_c66d, 0x00cc_7832);
pub(crate) const CITY_DARK: [Colour; 4] =
    shades!(0x007d_7a86, 0x005b_5966, 0x0040_3f4a, 0x002a_2a32);

pub(crate) const COMET: [Colour; 3] = shades!(0x00df_f3f7, 0x008f_c9d6, 0x003f_6f80);

pub(crate) const ICE_CRACK: [Colour; 4] =
    shades!(0x007f_b0c4, 0x005a_8ba0, 0x003c_6274, 0x0027_424f);
pub(crate) const ICE_SHEET: [Colour; 4] =
    shades!(0x00f2_fbff, 0x00bf_e3ee, 0x007f_b0c4, 0x004a_7588);

pub(crate) const EYE_CORE: [Colour; 4] =
    shades!(0x00ff_ffff, 0x00e2_f0fb, 0x00a9_c4e0, 0x006d_8db0);
pub(crate) const EYE_WALL: [Colour; 4] =
    shades!(0x002c_5685, 0x0025_4a73, 0x001c_3450, 0x0014_253a);
pub(crate) const STORM_DARK: [Colour; 4] =
    shades!(0x00a9_cdf2, 0x006f_a3d8, 0x0046_719c, 0x0029_4560);
pub(crate) const STORM_LIGHT: [Colour; 4] =
    shades!(0x00c9_def2, 0x008f_b6dc, 0x005a_83a8, 0x0034_5068);

pub(crate) const HOOP_BACK: [Colour; 3] = shades!(0x0045_746f, 0x008f_d0c6, 0x0045_746f);
pub(crate) const HOOP_FRONT: [Colour; 3] = shades!(0x006a_a9a1, 0x00cd_eee8, 0x006a_a9a1);
pub(crate) const TEAL_LIGHT: [Colour; 4] =
    shades!(0x00bf_e8e0, 0x006a_a9a1, 0x0045_746f, 0x0026_4644);
pub(crate) const TEAL_DARK: [Colour; 4] =
    shades!(0x008f_c7bd, 0x004f_9a94, 0x002f_5f63, 0x001b_3a3f);

pub(crate) const RUST_DARK: [Colour; 4] =
    shades!(0x00c9_8a72, 0x00a3_614d, 0x006f_4136, 0x0043_2a26);
pub(crate) const RUST: [Colour; 4] = shades!(0x00e0_a98c, 0x00bd_7a5f, 0x0084_4f3f, 0x004f_322b);

pub(crate) const CAGE_GLOW: Colour = Colour(0x0028_517d);
pub(crate) const CAGE_BAR: [Colour; 4] =
    shades!(0x00cf_e6ff, 0x009c_c8ff, 0x0058_9df6, 0x003f_7cbc);
pub(crate) const CAGE_LIT: [Colour; 4] =
    shades!(0x00ff_ffff, 0x00ff_ffff, 0x00df_eeff, 0x009c_c8ff);
pub(crate) const CAGE_CELL: [Colour; 4] =
    shades!(0x006d_7277, 0x0050_555a, 0x0037_3b3f, 0x0025_282b);

pub(crate) const CLOUD: [Colour; 4] = shades!(0x00df_e1e5, 0x00df_e1e5, 0x0094_9799, 0x007d_8286);
pub(crate) const LAND: [Colour; 3] = shades!(0x0098_bd80, 0x007e_a868, 0x005d_7f4c);
pub(crate) const FOREST: Colour = Colour(0x0033_472c);
pub(crate) const OCEAN: [Colour; 4] = shades!(0x0058_9df6, 0x003f_7cbc, 0x002c_5685, 0x001d_3350);
pub(crate) const MOON: [Colour; 4] = shades!(0x00df_e1e5, 0x0094_9799, 0x007d_8286, 0x005c_6164);

pub(crate) const HORIZON: Colour = Colour(0x0005_0507);
pub(crate) const DISC: [Colour; 6] = shades!(
    0x002a_1f38,
    0x004a_3560,
    0x007b_5f97,
    0x00c3_a6d8,
    0x00ec_dcf6,
    0x00ff_ffff
);
