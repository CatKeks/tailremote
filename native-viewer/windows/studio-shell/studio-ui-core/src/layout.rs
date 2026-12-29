// TailRemote Native Studio Shell — Deterministic DPI-Aware Layout Engine
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).
//
// Designed for 1280x800 (older MacBook / compact laptop) up to 4K monitors
// across 100%, 125%, and 150% DPI scaling with zero overlapping controls.

use crate::theme::scale_px;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub const fn empty() -> Self {
        Self { x: 0, y: 0, w: 0, h: 0 }
    }

    pub const fn right(self) -> i32 {
        self.x + self.w
    }

    pub const fn bottom(self) -> i32 {
        self.y + self.h
    }

    pub const fn is_valid(self) -> bool {
        self.w > 0 && self.h > 0
    }

    pub const fn contains(self, px: i32, py: i32) -> bool {
        self.is_valid() && px >= self.x && px < self.right() && py >= self.y && py < self.bottom()
    }

    pub fn inset(self, pad: i32) -> Self {
        Self {
            x: self.x + pad,
            y: self.y + pad,
            w: (self.w - pad * 2).max(0),
            h: (self.h - pad * 2).max(0),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SessionLayout {
    pub viewport: Rect,
    pub top_bar: Rect,
    pub video_stage: Rect,
    pub right_panel: Rect,
    pub mixer_bar: Rect,
    pub settings_popover: Rect,
    pub right_panel_visible: bool,
    pub mixer_compact: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct HomeLayout {
    pub viewport: Rect,
    pub top_bar: Rect,
    pub banner: Rect,
    pub room_list: Rect,
    pub footer_bar: Rect,
    pub settings_popover: Rect,
}

pub fn compute_session_layout(
    viewport_w: i32,
    viewport_h: i32,
    dpi_scale: f32,
    right_panel_requested: bool,
    compact_mode: bool,
    fullscreen: bool,
    settings_open: bool,
) -> SessionLayout {
    if viewport_w < 64 || viewport_h < 64 {
        return SessionLayout::default();
    }

    let top_h = if fullscreen {
        scale_px(32, dpi_scale)
    } else {
        scale_px(38, dpi_scale)
    };

    // Compact mode or short viewports (e.g. 1280x800 at 150% DPI) automatically use
    // a slim mixer strip so the Cubase/DAW video stage always dominates the screen.
    let auto_compact_h = viewport_h < scale_px(640, dpi_scale);
    let mixer_compact = compact_mode || auto_compact_h;

    let mixer_h = if fullscreen {
        0
    } else if mixer_compact {
        scale_px(76, dpi_scale)
    } else {
        scale_px(156, dpi_scale)
    };

    let desired_right_w = scale_px(252, dpi_scale);
    let min_stage_w = scale_px(460, dpi_scale);
    let right_visible = !fullscreen && !compact_mode && right_panel_requested && (viewport_w - desired_right_w >= min_stage_w);
    let right_w = if right_visible { desired_right_w } else { 0 };

    let settings_h = if settings_open && !fullscreen {
        scale_px(108, dpi_scale).min((viewport_h - top_h - mixer_h) / 2).max(0)
    } else {
        0
    };

    let content_y = top_h + settings_h;
    let content_h = (viewport_h - content_y - mixer_h).max(0);
    let stage_w = (viewport_w - right_w).max(0);

    let top_bar = Rect::new(0, 0, viewport_w, top_h);
    let settings_popover = if settings_h > 0 {
        Rect::new(0, top_h, viewport_w, settings_h)
    } else {
        Rect::empty()
    };
    let video_stage = Rect::new(0, content_y, stage_w, content_h);
    let right_panel = if right_visible {
        Rect::new(stage_w, content_y, right_w, content_h)
    } else {
        Rect::empty()
    };
    let mixer_bar = if mixer_h > 0 {
        Rect::new(0, viewport_h - mixer_h, viewport_w, mixer_h)
    } else {
        Rect::empty()
    };

    SessionLayout {
        viewport: Rect::new(0, 0, viewport_w, viewport_h),
        top_bar,
        video_stage,
        right_panel,
        mixer_bar,
        settings_popover,
        right_panel_visible: right_visible,
        mixer_compact,
    }
}

pub fn compute_home_layout(
    viewport_w: i32,
    viewport_h: i32,
    dpi_scale: f32,
    settings_open: bool,
) -> HomeLayout {
    if viewport_w < 64 || viewport_h < 64 {
        return HomeLayout::default();
    }
    let pad = scale_px(16, dpi_scale);
    let top_h = scale_px(44, dpi_scale);
    let banner_h = scale_px(34, dpi_scale);
    let footer_h = scale_px(44, dpi_scale);

    let max_content_w = scale_px(960, dpi_scale).min(viewport_w - pad * 2).max(0);
    let content_x = ((viewport_w - max_content_w) / 2).max(pad);

    let top_bar = Rect::new(0, 0, viewport_w, top_h);
    let banner = Rect::new(content_x, top_h + pad, max_content_w, banner_h);
    let list_y = banner.bottom() + scale_px(12, dpi_scale);
    let list_h = (viewport_h - list_y - footer_h - pad).max(0);
    let room_list = Rect::new(content_x, list_y, max_content_w, list_h);
    let footer_bar = Rect::new(0, viewport_h - footer_h, viewport_w, footer_h);

    let settings_popover = if settings_open {
        let pop_w = scale_px(420, dpi_scale).min(viewport_w - scale_px(24, dpi_scale));
        let pop_h = scale_px(310, dpi_scale).min(viewport_h - top_h - scale_px(24, dpi_scale));
        let pop_x = (viewport_w - pop_w - scale_px(12, dpi_scale)).max(scale_px(12, dpi_scale));
        let pop_y = top_h + scale_px(8, dpi_scale);
        Rect::new(pop_x, pop_y, pop_w.max(0), pop_h.max(0))
    } else {
        Rect::empty()
    };

    HomeLayout {
        viewport: Rect::new(0, 0, viewport_w, viewport_h),
        top_bar,
        banner,
        room_list,
        footer_bar,
        settings_popover,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_1280x800_at_100_125_150_dpi() {
        for &dpi in &[1.0f32, 1.25f32, 1.5f32] {
            let l = compute_session_layout(1280, 800, dpi, true, false, false, false);
            assert!(l.video_stage.is_valid(), "video stage invalid at dpi {dpi}");
            assert!(l.video_stage.w >= 600, "video stage too narrow at dpi {dpi}: {}", l.video_stage.w);
            assert!(l.video_stage.h >= 360, "video stage too short at dpi {dpi}: {}", l.video_stage.h);
            assert_eq!(l.top_bar.bottom(), l.video_stage.y);
            assert_eq!(l.video_stage.bottom(), l.mixer_bar.y);
            if l.right_panel_visible {
                assert_eq!(l.video_stage.right(), l.right_panel.x);
                assert_eq!(l.right_panel.right(), 1280);
            } else {
                assert_eq!(l.video_stage.right(), 1280);
            }
        }
    }

    #[test]
    fn test_minimized_and_fullscreen_layouts() {
        let min_l = compute_session_layout(0, 0, 1.0, true, false, false, false);
        assert!(!min_l.video_stage.is_valid());

        let fs = compute_session_layout(1920, 1080, 1.0, true, false, true, false);
        assert!(!fs.right_panel_visible);
        assert!(!fs.mixer_bar.is_valid());
        assert_eq!(fs.video_stage.w, 1920);
        assert_eq!(fs.video_stage.bottom(), 1080);
    }

    #[test]
    fn test_settings_bar_never_overlaps_child_video_hwnd() {
        for &dpi in &[1.0f32, 1.25f32, 1.5f32] {
            let l = compute_session_layout(1280, 800, dpi, true, false, false, true);
            assert!(l.settings_popover.is_valid());
            assert_eq!(l.top_bar.bottom(), l.settings_popover.y);
            assert_eq!(l.settings_popover.bottom(), l.video_stage.y);
            assert!(l.video_stage.h >= 240, "stage too short with settings open at dpi {dpi}: {}", l.video_stage.h);
        }
    }
}
