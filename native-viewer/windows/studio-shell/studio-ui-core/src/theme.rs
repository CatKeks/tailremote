// TailRemote Native Studio Shell v2 — Original Graphite Studio Theme Tokens
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).
//
// Disciplined native desktop styling: cold graphite surfaces, crisp 1px hairlines,
// calm cyan/teal functional accent, native Segoe UI + Consolas typography,
// zero gradients, zero neon glow, zero oversized decorative cards.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    /// Win32 COLORREF (0x00BBGGRR).
    pub const fn to_colorref(self) -> u32 {
        (self.0 as u32) | ((self.1 as u32) << 8) | ((self.2 as u32) << 16)
    }
}

pub mod palette {
    use super::Rgb;

    // Neutral cold graphite surfaces
    pub const BG_CANVAS: Rgb = Rgb(0x14, 0x16, 0x1A);
    pub const BG_CHROME: Rgb = Rgb(0x19, 0x1C, 0x22);
    pub const BG_SURFACE: Rgb = Rgb(0x1E, 0x22, 0x29);
    pub const BG_ELEVATED: Rgb = Rgb(0x25, 0x2A, 0x33);
    pub const BG_STAGE_IDLE: Rgb = Rgb(0x0D, 0x0F, 0x12);
    pub const BG_INPUT: Rgb = Rgb(0x12, 0x15, 0x19);
    pub const BG_CONTROL: Rgb = Rgb(0x28, 0x2E, 0x38);
    pub const BG_CONTROL_DISABLED: Rgb = Rgb(0x1D, 0x21, 0x28);

    // Hairline borders & keyboard focus ring
    pub const BORDER_SUBTLE: Rgb = Rgb(0x2B, 0x31, 0x3C);
    pub const BORDER_STRONG: Rgb = Rgb(0x3E, 0x47, 0x56);
    pub const FOCUS_RING: Rgb = Rgb(0x2B, 0xC4, 0xDB);

    // Typography hierarchy
    pub const TEXT_PRIMARY: Rgb = Rgb(0xEC, 0xEF, 0xF4);
    pub const TEXT_SECONDARY: Rgb = Rgb(0xA0, 0xAA, 0xB8);
    pub const TEXT_MUTED: Rgb = Rgb(0x6D, 0x77, 0x87);
    pub const TEXT_DISABLED: Rgb = Rgb(0x55, 0x5E, 0x6D);

    // Calm cyan / teal functional accent
    pub const ACCENT_CYAN: Rgb = Rgb(0x24, 0xB8, 0xCF);
    pub const ACCENT_TEAL_BG: Rgb = Rgb(0x16, 0x3A, 0x43);
    pub const ACCENT_TEAL_BORDER: Rgb = Rgb(0x20, 0x7F, 0x91);

    // Semantic audio & danger states
    pub const METER_BG: Rgb = Rgb(0x10, 0x12, 0x16);
    pub const METER_GREEN: Rgb = Rgb(0x38, 0xB2, 0x54);
    pub const METER_AMBER: Rgb = Rgb(0xE6, 0xA2, 0x1E);
    pub const METER_RED: Rgb = Rgb(0xD9, 0x45, 0x45);

    pub const DANGER_BG: Rgb = Rgb(0x4D, 0x1E, 0x22);
    pub const DANGER_BORDER: Rgb = Rgb(0xA8, 0x3B, 0x44);
    pub const DANGER_FG: Rgb = Rgb(0xF6, 0xA5, 0xAA);

    pub const SOLO_BG: Rgb = Rgb(0x4B, 0x3B, 0x16);
    pub const SOLO_BORDER: Rgb = Rgb(0xB8, 0x91, 0x2E);
    pub const SOLO_FG: Rgb = Rgb(0xF4, 0xCE, 0x62);

    pub const DEMO_BG: Rgb = Rgb(0x2A, 0x24, 0x18);
    pub const DEMO_BORDER: Rgb = Rgb(0x6C, 0x58, 0x29);
    pub const DEMO_FG: Rgb = Rgb(0xE2, 0xBE, 0x6F);
}

/// Scales logical pixels cleanly for 100% / 125% / 150% / 200% DPI.
pub fn scale_px(logical: i32, dpi_scale: f32) -> i32 {
    let clamped = dpi_scale.clamp(1.0, 3.0);
    ((logical as f32) * clamped).round() as i32
}

#[derive(Clone, Copy, Debug)]
pub struct TypographyMetrics {
    pub heading_px: i32,
    pub subheading_px: i32,
    pub body_px: i32,
    pub caption_px: i32,
    pub mono_px: i32,
}

impl TypographyMetrics {
    pub fn for_dpi(dpi_scale: f32) -> Self {
        Self {
            heading_px: scale_px(18, dpi_scale),
            subheading_px: scale_px(14, dpi_scale),
            body_px: scale_px(13, dpi_scale),
            caption_px: scale_px(11, dpi_scale),
            mono_px: scale_px(12, dpi_scale),
        }
    }
}
