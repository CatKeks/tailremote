// TailRemote Native Studio Shell — Original Graphite Studio Theme Tokens
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).
//
// Calm neutral graphite surfaces, hairline borders, cyan/teal functional accent,
// compact typography, zero gradients, zero neon glow, zero oversized cards.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    /// Win32 COLORREF (0x00BBGGRR) for zero-overhead GDI rendering.
    pub const fn to_colorref(self) -> u32 {
        (self.0 as u32) | ((self.1 as u32) << 8) | ((self.2 as u32) << 16)
    }
}

pub mod palette {
    use super::Rgb;

    // Neutral cold graphite surfaces
    pub const BG_CANVAS: Rgb = Rgb(0x13, 0x15, 0x18);
    pub const BG_TOPBAR: Rgb = Rgb(0x18, 0x1B, 0x20);
    pub const BG_SURFACE: Rgb = Rgb(0x1B, 0x1F, 0x25);
    pub const BG_ELEVATED: Rgb = Rgb(0x22, 0x27, 0x2F);
    pub const BG_STAGE_IDLE: Rgb = Rgb(0x0E, 0x10, 0x13);
    pub const BG_CONTROL: Rgb = Rgb(0x26, 0x2C, 0x35);
    pub const BG_CONTROL_HOVER: Rgb = Rgb(0x2F, 0x36, 0x42);

    // Hairline borders
    pub const BORDER_HAIRLINE: Rgb = Rgb(0x2C, 0x33, 0x3D);
    pub const BORDER_STRONG: Rgb = Rgb(0x3D, 0x46, 0x54);

    // Typography
    pub const TEXT_PRIMARY: Rgb = Rgb(0xE6, 0xEA, 0xF0);
    pub const TEXT_SECONDARY: Rgb = Rgb(0x9A, 0xA4, 0xB2);
    pub const TEXT_MUTED: Rgb = Rgb(0x68, 0x73, 0x82);

    // Functional cyan / teal studio accent (flat, non-neon)
    pub const ACCENT_CYAN: Rgb = Rgb(0x22, 0xB8, 0xCF);
    pub const ACCENT_TEAL_BG: Rgb = Rgb(0x16, 0x39, 0x42);
    pub const ACCENT_TEAL_BORDER: Rgb = Rgb(0x1F, 0x7A, 0x8C);

    // Status & audio metering
    pub const METER_BG: Rgb = Rgb(0x10, 0x13, 0x17);
    pub const METER_GREEN: Rgb = Rgb(0x37, 0xB2, 0x4D);
    pub const METER_AMBER: Rgb = Rgb(0xE8, 0xA3, 0x17);
    pub const METER_RED: Rgb = Rgb(0xD9, 0x41, 0x41);

    // Mute / Solo / Demo badges
    pub const MUTE_ACTIVE_BG: Rgb = Rgb(0x52, 0x1E, 0x22);
    pub const MUTE_ACTIVE_FG: Rgb = Rgb(0xF5, 0x8A, 0x8A);
    pub const SOLO_ACTIVE_BG: Rgb = Rgb(0x4F, 0x3D, 0x15);
    pub const SOLO_ACTIVE_FG: Rgb = Rgb(0xF5, 0xC8, 0x4C);
    pub const DEMO_BADGE_BG: Rgb = Rgb(0x2B, 0x25, 0x17);
    pub const DEMO_BADGE_BORDER: Rgb = Rgb(0x6B, 0x56, 0x26);
    pub const DEMO_BADGE_FG: Rgb = Rgb(0xE3, 0xBC, 0x68);
}

/// Scales a logical pixel dimension for 100% / 125% / 150% / 200% DPI cleanly.
pub fn scale_px(logical: i32, dpi_scale: f32) -> i32 {
    let clamped = dpi_scale.clamp(1.0, 3.0);
    ((logical as f32) * clamped).round() as i32
}

#[derive(Clone, Copy, Debug)]
pub struct TypographyMetrics {
    pub font_ui_px: i32,
    pub font_small_px: i32,
    pub font_mono_px: i32,
    pub font_title_px: i32,
}

impl TypographyMetrics {
    pub fn for_dpi(dpi_scale: f32) -> Self {
        Self {
            font_ui_px: scale_px(13, dpi_scale),
            font_small_px: scale_px(11, dpi_scale),
            font_mono_px: scale_px(12, dpi_scale),
            font_title_px: scale_px(15, dpi_scale),
        }
    }
}
