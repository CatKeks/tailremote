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
    pub const BG_CANVAS: Rgb = Rgb(0x14, 0x14, 0x15);
    pub const BG_CHROME: Rgb = Rgb(0x18, 0x18, 0x19);
    pub const BG_SURFACE: Rgb = Rgb(0x20, 0x20, 0x22);
    pub const BG_ELEVATED: Rgb = Rgb(0x28, 0x28, 0x2A);
    pub const BG_STAGE_IDLE: Rgb = Rgb(0x10, 0x10, 0x11);
    pub const BG_INPUT: Rgb = Rgb(0x16, 0x16, 0x17);
    pub const BG_CONTROL: Rgb = Rgb(0x34, 0x34, 0x37);
    pub const BG_CONTROL_DISABLED: Rgb = Rgb(0x23, 0x23, 0x25);

    // Hairline borders & keyboard focus ring
    pub const BORDER_SUBTLE: Rgb = Rgb(0x35, 0x35, 0x38);
    pub const BORDER_STRONG: Rgb = Rgb(0x4C, 0x4C, 0x4F);
    pub const FOCUS_RING: Rgb = Rgb(0x2B, 0xC4, 0xDB);

    // Typography hierarchy
    pub const TEXT_PRIMARY: Rgb = Rgb(0xEC, 0xEF, 0xF4);
    pub const TEXT_SECONDARY: Rgb = Rgb(0xAE, 0xAE, 0xB1);
    pub const TEXT_MUTED: Rgb = Rgb(0x91, 0x91, 0x95);
    pub const TEXT_DISABLED: Rgb = Rgb(0x55, 0x5E, 0x6D);

    // Calm cyan / teal functional accent
    pub const ACCENT_CYAN: Rgb = Rgb(0xA4, 0xD4, 0xB6);
    pub const ACCENT_TEAL_BG: Rgb = Rgb(0x33, 0x33, 0x35);
    pub const ACCENT_TEAL_BORDER: Rgb = Rgb(0x55, 0x55, 0x58);

    // Semantic audio & danger states
    pub const METER_BG: Rgb = Rgb(0x10, 0x12, 0x16);
    pub const METER_GREEN: Rgb = Rgb(0x79, 0xC8, 0x9B);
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
            heading_px: scale_px(20, dpi_scale),
            subheading_px: scale_px(15, dpi_scale),
            body_px: scale_px(14, dpi_scale),
            caption_px: scale_px(12, dpi_scale),
            mono_px: scale_px(12, dpi_scale),
        }
    }
}
