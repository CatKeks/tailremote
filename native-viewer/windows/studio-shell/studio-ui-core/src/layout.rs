// TailRemote Native Studio Shell v2 — Deterministic DPI-Aware Layout Solver
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).
//
// Verified across 1280x800, 1200x700, 1024x768 at 100%, 125%, and 150% DPI.
// Main Session view maximizes remote video stage area with NO permanent bottom mixer.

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
pub struct HomeLayout {
    pub viewport: Rect,
    pub header_bar: Rect,
    pub main_column: Rect,
    pub actions_box: Rect,
    pub recent_box: Rect,
    pub local_demo_box: Rect,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PreflightLayout {
    pub viewport: Rect,
    pub header_bar: Rect,
    pub dialog_frame: Rect,
    pub body_area: Rect,
    pub footer_area: Rect,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SessionLayout {
    pub viewport: Rect,
    pub status_hud: Rect,
    pub video_stage: Rect,
    pub right_sidebar: Rect,
    pub control_toolbar: Rect,
    pub sidebar_visible: bool,
}

pub fn compute_home_layout(viewport_w: i32, viewport_h: i32, dpi_scale: f32) -> HomeLayout {
    if viewport_w < 64 || viewport_h < 64 {
        return HomeLayout::default();
    }
    let s = |v: i32| scale_px(v, dpi_scale);
    let header_h = s(44);
    let pad = s(20);
    let gap = s(12);

    let col_w = s(720).min(viewport_w - pad * 2).max(s(320).min(viewport_w));
    let col_x = ((viewport_w - col_w) / 2).max(0);
    let col_y = header_h + s(18);
    let col_h = (viewport_h - col_y - pad).max(0);

    let actions_h = s(134).min(col_h / 2).max(s(96).min(col_h));
    let demo_h = s(86).min((col_h - actions_h - gap).max(0));
    let recent_y = col_y + actions_h + gap;
    let recent_h = (col_h - actions_h - demo_h - gap * 2).max(0);
    let demo_y = col_y + col_h - demo_h;

    HomeLayout {
        viewport: Rect::new(0, 0, viewport_w, viewport_h),
        header_bar: Rect::new(0, 0, viewport_w, header_h),
        main_column: Rect::new(col_x, col_y, col_w, col_h),
        actions_box: Rect::new(col_x, col_y, col_w, actions_h),
        recent_box: Rect::new(col_x, recent_y, col_w, recent_h),
        local_demo_box: Rect::new(col_x, demo_y, col_w, demo_h),
    }
}

pub fn compute_preflight_layout(viewport_w: i32, viewport_h: i32, dpi_scale: f32) -> PreflightLayout {
    if viewport_w < 64 || viewport_h < 64 {
        return PreflightLayout::default();
    }
    let s = |v: i32| scale_px(v, dpi_scale);
    let header_h = s(44);
    let pad = s(16);

    let dlg_w = s(640).min(viewport_w - pad * 2).max(s(360).min(viewport_w));
    let dlg_h = s(470).min(viewport_h - header_h - pad * 2).max(s(300).min(viewport_h - header_h));
    let dlg_x = ((viewport_w - dlg_w) / 2).max(0);
    let dlg_y = header_h + ((viewport_h - header_h - dlg_h) / 2).max(pad / 2);

    let footer_h = s(52);
    let dialog_frame = Rect::new(dlg_x, dlg_y, dlg_w, dlg_h);
    let body_area = Rect::new(dlg_x, dlg_y, dlg_w, (dlg_h - footer_h).max(0));
    let footer_area = Rect::new(dlg_x, dlg_y + (dlg_h - footer_h).max(0), dlg_w, footer_h.min(dlg_h));

    PreflightLayout {
        viewport: Rect::new(0, 0, viewport_w, viewport_h),
        header_bar: Rect::new(0, 0, viewport_w, header_h),
        dialog_frame,
        body_area,
        footer_area,
    }
}

/// Computes the Session layout:
/// - Slim top status HUD (30-32 logical px)
/// - Maximum central video stage (real child HWND)
/// - Collapsible right sidebar (closed by default, zero overlap when open)
/// - Compact bottom control toolbar (48 logical px; NO permanent mixer bar)
pub fn compute_session_layout(
    viewport_w: i32,
    viewport_h: i32,
    dpi_scale: f32,
    sidebar_open: bool,
    fullscreen: bool,
) -> SessionLayout {
    if viewport_w < 64 || viewport_h < 64 {
        return SessionLayout::default();
    }
    let s = |v: i32| scale_px(v, dpi_scale);

    let hud_h = if fullscreen { s(28) } else { s(32) };
    let toolbar_h = if fullscreen { 0 } else { s(48) };

    let desired_sidebar_w = s(296).min(viewport_w / 3);
    let min_stage_w = s(420);
    let sidebar_visible = !fullscreen && sidebar_open && (viewport_w - desired_sidebar_w >= min_stage_w);
    let sidebar_w = if sidebar_visible { desired_sidebar_w } else { 0 };

    let stage_w = (viewport_w - sidebar_w).max(0);
    let stage_h = (viewport_h - hud_h - toolbar_h).max(0);

    SessionLayout {
        viewport: Rect::new(0, 0, viewport_w, viewport_h),
        status_hud: Rect::new(0, 0, viewport_w, hud_h),
        video_stage: Rect::new(0, hud_h, stage_w, stage_h),
        right_sidebar: if sidebar_visible {
            Rect::new(stage_w, hud_h, sidebar_w, stage_h)
        } else {
            Rect::empty()
        },
        control_toolbar: if toolbar_h > 0 {
            Rect::new(0, viewport_h - toolbar_h, viewport_w, toolbar_h)
        } else {
            Rect::empty()
        },
        sidebar_visible,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_session_layouts_across_resolutions_and_dpis() {
        let sizes = [(1280, 800), (1200, 700), (1024, 768)];
        let dpis = [1.0f32, 1.25f32, 1.5f32];

        for &(w, h) in &sizes {
            for &dpi in &dpis {
                // Collapsed default: full width video stage, >= 82% vertical area at 100% DPI
                let collapsed = compute_session_layout(w, h, dpi, false, false);
                assert!(!collapsed.sidebar_visible);
                assert_eq!(collapsed.video_stage.w, w);
                assert_eq!(collapsed.status_hud.bottom(), collapsed.video_stage.y);
                assert_eq!(collapsed.video_stage.bottom(), collapsed.control_toolbar.y);
                assert_eq!(collapsed.control_toolbar.bottom(), h);
                assert!(collapsed.video_stage.h >= (h * 75) / 100, "stage too short at {w}x{h} dpi {dpi}");

                // Sidebar open: never overlaps video stage
                let expanded = compute_session_layout(w, h, dpi, true, false);
                if expanded.sidebar_visible {
                    assert_eq!(expanded.video_stage.right(), expanded.right_sidebar.x);
                    assert_eq!(expanded.right_sidebar.right(), w);
                    assert_eq!(expanded.video_stage.h, expanded.right_sidebar.h);
                } else {
                    assert_eq!(expanded.video_stage.w, w);
                }
            }
        }
    }

    #[test]
    fn test_home_and_preflight_layouts_never_overflow() {
        for &(w, h) in &[(1280, 800), (1200, 700), (1024, 768)] {
            for &dpi in &[1.0f32, 1.25f32, 1.5f32] {
                let hl = compute_home_layout(w, h, dpi);
                assert!(hl.actions_box.is_valid());
                assert!(hl.local_demo_box.is_valid());
                assert!(hl.local_demo_box.bottom() <= h);
                assert!(hl.actions_box.bottom() <= hl.recent_box.y);

                let pl = compute_preflight_layout(w, h, dpi);
                assert!(pl.dialog_frame.is_valid());
                assert!(pl.dialog_frame.right() <= w);
                assert!(pl.dialog_frame.bottom() <= h);
                assert_eq!(pl.body_area.bottom(), pl.footer_area.y);
            }
        }
    }

    #[test]
    fn test_minimized_and_fullscreen() {
        let m = compute_session_layout(0, 0, 1.0, true, false);
        assert!(!m.video_stage.is_valid());

        let fs = compute_session_layout(1280, 800, 1.0, true, true);
        assert!(!fs.sidebar_visible);
        assert!(!fs.control_toolbar.is_valid());
        assert_eq!(fs.video_stage.w, 1280);
        assert_eq!(fs.video_stage.bottom(), 800);
    }
}
