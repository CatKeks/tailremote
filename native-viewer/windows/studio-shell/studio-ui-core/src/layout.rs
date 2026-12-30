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
    pub media_area: Rect,
    pub camera_tiles: [Rect; 3],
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

/// Media-first layout. The single real decoder child is always the selected
/// screen tile; camera slots are allocated only for sources supplied by the
/// caller (local camera-off tile counts as one). No UI is drawn over child HWND.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RoomView {
    #[default]
    Focus,
    Gallery,
}

pub fn compute_room_layout(
    viewport_w: i32,
    viewport_h: i32,
    dpi_scale: f32,
    sidebar_open: bool,
    fullscreen: bool,
    view: RoomView,
    camera_count: usize,
) -> SessionLayout {
    if viewport_w < 64 || viewport_h < 64 {
        return SessionLayout::default();
    }
    let s = |v: i32| scale_px(v, dpi_scale);
    let margin = s(12);
    let gap = s(8);
    let hud_h = if fullscreen { s(32) } else { s(40) };
    let toolbar_h = if fullscreen { 0 } else { s(56) };
    let desired_sidebar_w = s(300).min(viewport_w / 3);
    let sidebar_visible = !fullscreen && sidebar_open &&
        viewport_w - desired_sidebar_w >= s(400) && desired_sidebar_w >= s(190);
    let sidebar_w = if sidebar_visible { desired_sidebar_w } else { 0 };
    let content_h = (viewport_h - hud_h - toolbar_h - margin * 2).max(0);
    let media_w = (viewport_w - margin * 2 - sidebar_w -
        if sidebar_visible { gap } else { 0 }).max(0);
    let media = Rect::new(margin, hud_h + margin, media_w, content_h);
    let cameras = camera_count.min(3);
    let mut camera_tiles = [Rect::empty(); 3];
    let mut screen = media;

    if cameras > 0 && media.is_valid() {
        let in_gallery = view == RoomView::Gallery && !fullscreen;
        if in_gallery && media.w >= s(320) && media.h >= s(240) {
            // 2 equal tiles for just the local participant + screen; 2x2 for
            // three or four feeds. Never fabricate a participant for a blank slot.
            let cols = 2;
            let rows = if cameras == 1 { 1 } else { 2 };
            let tile_w = (media.w - gap) / cols;
            let tile_h = (media.h - gap * (rows - 1)) / rows;
            screen = Rect::new(media.x, media.y, tile_w, tile_h);
            for (i, tile) in camera_tiles.iter_mut().take(cameras).enumerate() {
                let idx = i as i32 + 1;
                *tile = Rect::new(media.x + (idx % cols) * (tile_w + gap),
                    media.y + (idx / cols) * (tile_h + gap), tile_w, tile_h);
            }
        } else if media.w >= s(350) {
            let strip_w = (media.w / 4).min(s(300)).max(s(96));
            let screen_w = (media.w - gap - strip_w).max(0);
            screen = Rect::new(media.x, media.y, screen_w, media.h);
            let strip_x = screen.right() + gap;
            let tile_h = ((media.h - gap * (cameras as i32 - 1)) / cameras as i32)
                .min(strip_w * 3 / 4).max(0);
            let occupied = tile_h * cameras as i32 + gap * (cameras as i32 - 1);
            let strip_y = media.y + (media.h - occupied).max(0) / 2;
            for (i, tile) in camera_tiles.iter_mut().take(cameras).enumerate() {
                *tile = Rect::new(strip_x, strip_y + i as i32 * (tile_h + gap), strip_w, tile_h);
            }
        }
    }

    SessionLayout {
        media_area: media,
        camera_tiles,
        viewport: Rect::new(0, 0, viewport_w, viewport_h),
        status_hud: Rect::new(0, 0, viewport_w, hud_h),
        video_stage: screen,
        right_sidebar: if sidebar_visible {
            Rect::new(media.right() + gap, media.y, sidebar_w, media.h)
        } else { Rect::empty() },
        control_toolbar: if toolbar_h > 0 {
            Rect::new(0, viewport_h - toolbar_h, viewport_w, toolbar_h)
        } else { Rect::empty() },
        sidebar_visible,
    }
}

/// Compatibility helper: focused screen with cameras hidden.
pub fn compute_session_layout(
    viewport_w: i32, viewport_h: i32, dpi_scale: f32,
    sidebar_open: bool, fullscreen: bool,
) -> SessionLayout {
    compute_room_layout(viewport_w, viewport_h, dpi_scale, sidebar_open,
        fullscreen, RoomView::Focus, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_session_layouts_across_resolutions_and_dpis() {
        for &(w,h) in &[(1280,800),(1200,700),(1024,768)] {
            for &dpi in &[1.0,1.25,1.5] {
                for view in [RoomView::Focus, RoomView::Gallery] {
                    for camera_count in 0..=3 {
                        for sidebar in [false,true] {
                            for fullscreen in [false,true] {
                                let l = compute_room_layout(w,h,dpi,sidebar,fullscreen,view,camera_count);
                                assert!(l.video_stage.is_valid());
                                assert!(l.video_stage.x >= l.status_hud.x);
                                assert!(l.video_stage.y >= l.status_hud.bottom());
                                if l.control_toolbar.is_valid() {
                                    assert!(l.video_stage.bottom() <= l.control_toolbar.y);
                                }
                                assert!(l.video_stage.right() <= w && l.video_stage.bottom() <= h);
                                if l.sidebar_visible {
                                    assert!(l.video_stage.right() <= l.right_sidebar.x);
                                    assert!(l.right_sidebar.right() <= w);
                                }
                                let mut occupied = vec![l.video_stage];
                                for r in l.camera_tiles.iter().copied().filter(|r| r.is_valid()) {
                                    assert!(r.right() <= w && r.bottom() <= h);
                                    assert!(r.x >= l.media_area.x && r.y >= l.media_area.y &&
                                        r.right() <= l.media_area.right() && r.bottom() <= l.media_area.bottom());
                                    if l.sidebar_visible { assert!(r.right() <= l.right_sidebar.x); }
                                    for old in &occupied {
                                        assert!(r.right() <= old.x || r.x >= old.right() ||
                                            r.bottom() <= old.y || r.y >= old.bottom());
                                    }
                                    occupied.push(r);
                                }
                                assert_eq!(l.camera_tiles.iter().filter(|r| r.is_valid()).count(),camera_count);
                            }
                        }
                    }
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
        assert_eq!(fs.video_stage, fs.media_area);
        assert!(fs.video_stage.right() <= 1280);
        assert!(fs.video_stage.bottom() <= 800);
    }
}
