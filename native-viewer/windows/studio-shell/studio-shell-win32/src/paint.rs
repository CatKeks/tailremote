// TailRemote Native Studio Shell — Double-Buffered Graphite GDI Renderer & Hit Testing
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).

use crate::win32_sys::*;
use std::fs::File;
use std::io::Write;
use studio_ui_core::layout::{compute_home_layout, compute_session_layout, Rect};
use studio_ui_core::meters::db_to_norm;
use studio_ui_core::model::{
    AudioCodecTarget, ChannelKind, RightPanelTab, ScreenMode, StudioAppState, UiAction,
};
use studio_ui_core::theme::{palette, scale_px, Rgb, TypographyMetrics};

#[derive(Clone, Copy, Debug)]
pub enum HitKind {
    Action(UiAction),
    GainSlider { channel_idx: usize, track_rect: Rect },
}

#[derive(Clone, Copy, Debug)]
pub struct HitTarget {
    pub rect: Rect,
    pub kind: HitKind,
}

struct FontSet {
    ui: HFONT,
    ui_bold: HFONT,
    small: HFONT,
    mono: HFONT,
    title: HFONT,
}

impl FontSet {
    fn create(dpi_scale: f32) -> Self {
        let tm = TypographyMetrics::for_dpi(dpi_scale);
        let segoe = to_wide_null("Segoe UI");
        let consolas = to_wide_null("Consolas");
        unsafe {
            Self {
                ui: CreateFontW(-tm.font_ui_px, 0, 0, 0, FW_NORMAL, 0, 0, 0, 0, 0, 0, CLEARTYPE_QUALITY, 0, segoe.as_ptr()),
                ui_bold: CreateFontW(-tm.font_ui_px, 0, 0, 0, FW_SEMIBOLD, 0, 0, 0, 0, 0, 0, CLEARTYPE_QUALITY, 0, segoe.as_ptr()),
                small: CreateFontW(-tm.font_small_px, 0, 0, 0, FW_NORMAL, 0, 0, 0, 0, 0, 0, CLEARTYPE_QUALITY, 0, segoe.as_ptr()),
                mono: CreateFontW(-tm.font_mono_px, 0, 0, 0, FW_NORMAL, 0, 0, 0, 0, 0, 0, CLEARTYPE_QUALITY, 0, consolas.as_ptr()),
                title: CreateFontW(-tm.font_title_px, 0, 0, 0, FW_BOLD, 0, 0, 0, 0, 0, 0, CLEARTYPE_QUALITY, 0, segoe.as_ptr()),
            }
        }
    }
}

impl Drop for FontSet {
    fn drop(&mut self) {
        unsafe {
            if !self.ui.is_null() { DeleteObject(self.ui); }
            if !self.ui_bold.is_null() { DeleteObject(self.ui_bold); }
            if !self.small.is_null() { DeleteObject(self.small); }
            if !self.mono.is_null() { DeleteObject(self.mono); }
            if !self.title.is_null() { DeleteObject(self.title); }
        }
    }
}

fn fill_rect(hdc: HDC, r: Rect, color: Rgb) {
    if !r.is_valid() {
        return;
    }
    unsafe {
        let br = CreateSolidBrush(color.to_colorref());
        let wr = RECT { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() };
        FillRect(hdc, &wr, br);
        DeleteObject(br);
    }
}

fn draw_border(hdc: HDC, r: Rect, color: Rgb) {
    if !r.is_valid() {
        return;
    }
    unsafe {
        let pen = CreatePen(PS_SOLID, 1, color.to_colorref());
        let old = SelectObject(hdc, pen);
        let mut pt = POINT::default();
        MoveToEx(hdc, r.x, r.y, &mut pt);
        LineTo(hdc, r.right() - 1, r.y);
        LineTo(hdc, r.right() - 1, r.bottom() - 1);
        LineTo(hdc, r.x, r.bottom() - 1);
        LineTo(hdc, r.x, r.y);
        SelectObject(hdc, old);
        DeleteObject(pen);
    }
}

fn draw_hline(hdc: HDC, x0: i32, x1: i32, y: i32, color: Rgb) {
    unsafe {
        let pen = CreatePen(PS_SOLID, 1, color.to_colorref());
        let old = SelectObject(hdc, pen);
        let mut pt = POINT::default();
        MoveToEx(hdc, x0, y, &mut pt);
        LineTo(hdc, x1, y);
        SelectObject(hdc, old);
        DeleteObject(pen);
    }
}

fn draw_vline(hdc: HDC, x: i32, y0: i32, y1: i32, color: Rgb) {
    unsafe {
        let pen = CreatePen(PS_SOLID, 1, color.to_colorref());
        let old = SelectObject(hdc, pen);
        let mut pt = POINT::default();
        MoveToEx(hdc, x, y0, &mut pt);
        LineTo(hdc, x, y1);
        SelectObject(hdc, old);
        DeleteObject(pen);
    }
}

fn draw_text(hdc: HDC, r: Rect, text: &str, font: HFONT, color: Rgb, align: u32) {
    if !r.is_valid() || text.is_empty() {
        return;
    }
    let wide = to_wide_null(text);
    unsafe {
        let old_f = SelectObject(hdc, font);
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, color.to_colorref());
        let mut wr = RECT { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() };
        DrawTextW(
            hdc,
            wide.as_ptr(),
            (wide.len() as i32) - 1,
            &mut wr,
            align | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
        SelectObject(hdc, old_f);
    }
}

fn draw_button(
    hdc: HDC,
    hits: &mut Vec<HitTarget>,
    r: Rect,
    label: &str,
    font: HFONT,
    bg: Rgb,
    border: Rgb,
    fg: Rgb,
    action: UiAction,
) {
    fill_rect(hdc, r, bg);
    draw_border(hdc, r, border);
    draw_text(hdc, r.inset(2), label, font, fg, DT_CENTER);
    hits.push(HitTarget { rect: r, kind: HitKind::Action(action) });
}

fn draw_badge(hdc: HDC, r: Rect, label: &str, font: HFONT, bg: Rgb, border: Rgb, fg: Rgb) {
    fill_rect(hdc, r, bg);
    draw_border(hdc, r, border);
    draw_text(hdc, r.inset(2), label, font, fg, DT_CENTER);
}

/// Paints the entire parent chrome into a double-buffered offscreen bitmap and blits
/// atomically to `target_hdc`. Returns fresh hit-test targets for mouse interaction.
pub fn paint_shell(
    target_hdc: HDC,
    viewport_w: i32,
    viewport_h: i32,
    dpi_scale: f32,
    app: &StudioAppState,
    video_child_visible: bool,
) -> Vec<HitTarget> {
    let mut hits = Vec::with_capacity(64);
    if viewport_w <= 0 || viewport_h <= 0 {
        return hits;
    }

    unsafe {
        let mem_dc = CreateCompatibleDC(target_hdc);
        let mem_bmp = CreateCompatibleBitmap(target_hdc, viewport_w, viewport_h);
        let old_bmp = SelectObject(mem_dc, mem_bmp);

        let fonts = FontSet::create(dpi_scale);
        fill_rect(mem_dc, Rect::new(0, 0, viewport_w, viewport_h), palette::BG_CANVAS);

        match app.screen {
            ScreenMode::HomeRooms => {
                paint_home_screen(mem_dc, &fonts, viewport_w, viewport_h, dpi_scale, app, &mut hits);
            }
            ScreenMode::Session => {
                paint_session_screen(
                    mem_dc,
                    &fonts,
                    viewport_w,
                    viewport_h,
                    dpi_scale,
                    app,
                    video_child_visible,
                    &mut hits,
                );
            }
        }

        BitBlt(target_hdc, 0, 0, viewport_w, viewport_h, mem_dc, 0, 0, SRCCOPY);
        SelectObject(mem_dc, old_bmp);
        DeleteObject(mem_bmp);
        DeleteDC(mem_dc);
    }

    hits
}

fn paint_brand_mark(hdc: HDC, x: i32, y: i32, size: i32) {
    // Original minimal geometric mark: dual vertical studio bar glyph in cyan/teal.
    let bar_w = (size / 4).max(3);
    let gap = (size / 6).max(2);
    fill_rect(hdc, Rect::new(x, y, bar_w, size), palette::ACCENT_CYAN);
    fill_rect(hdc, Rect::new(x + bar_w + gap, y + size / 4, bar_w, (size * 3) / 4), palette::TEXT_PRIMARY);
    fill_rect(hdc, Rect::new(x + (bar_w + gap) * 2, y + size / 2, bar_w, size / 2), palette::TEXT_MUTED);
}

fn paint_home_screen(
    hdc: HDC,
    fonts: &FontSet,
    vw: i32,
    vh: i32,
    dpi: f32,
    app: &StudioAppState,
    hits: &mut Vec<HitTarget>,
) {
    let layout = compute_home_layout(vw, vh, dpi, app.settings_open);
    let s = |v: i32| scale_px(v, dpi);

    // Top bar
    fill_rect(hdc, layout.top_bar, palette::BG_TOPBAR);
    draw_hline(hdc, 0, vw, layout.top_bar.bottom() - 1, palette::BORDER_HAIRLINE);

    let mark_sz = s(16);
    paint_brand_mark(hdc, s(14), (layout.top_bar.h - mark_sz) / 2, mark_sz);
    draw_text(
        hdc,
        Rect::new(s(38), 0, s(210), layout.top_bar.h),
        "TailRemote Studio",
        fonts.title,
        palette::TEXT_PRIMARY,
        DT_LEFT,
    );
    draw_badge(
        hdc,
        Rect::new(s(200), s(10), s(126), layout.top_bar.h - s(20)),
        "LOCAL SHELL · DEMO",
        fonts.small,
        palette::DEMO_BADGE_BG,
        palette::DEMO_BADGE_BORDER,
        palette::DEMO_BADGE_FG,
    );

    let btn_h = s(26);
    let btn_y = (layout.top_bar.h - btn_h) / 2;
    let open_btn = Rect::new(vw - s(168), btn_y, s(154), btn_h);
    draw_button(
        hdc,
        hits,
        open_btn,
        "Open Demo Session",
        fonts.ui_bold,
        palette::ACCENT_TEAL_BG,
        palette::ACCENT_CYAN,
        palette::TEXT_PRIMARY,
        UiAction::StartDemoPlayback,
    );
    let set_btn = Rect::new(open_btn.x - s(88), btn_y, s(80), btn_h);
    draw_button(
        hdc,
        hits,
        set_btn,
        "Settings",
        fonts.ui,
        if app.settings_open { palette::ACCENT_TEAL_BG } else { palette::BG_CONTROL },
        if app.settings_open { palette::ACCENT_CYAN } else { palette::BORDER_HAIRLINE },
        palette::TEXT_PRIMARY,
        UiAction::ToggleSettings,
    );

    // Offline / Demo notice banner
    fill_rect(hdc, layout.banner, palette::DEMO_BADGE_BG);
    draw_border(hdc, layout.banner, palette::DEMO_BADGE_BORDER);
    draw_text(
        hdc,
        layout.banner.inset(s(10)),
        "DEMO SHELL: Transport/QUIC/Auth offline — no ports opened, no mic/camera/desktop capture. Native C ABI DLL runs synthetic H.264 + PCM.",
        fonts.small,
        palette::DEMO_BADGE_FG,
        DT_LEFT,
    );

    // Compact Studio Devices / Rooms list (flat horizontal table, no giant cards)
    let list_r = layout.room_list;
    fill_rect(hdc, list_r, palette::BG_SURFACE);
    draw_border(hdc, list_r, palette::BORDER_HAIRLINE);

    let hdr_h = s(30);
    let hdr_r = Rect::new(list_r.x, list_r.y, list_r.w, hdr_h);
    fill_rect(hdc, hdr_r, palette::BG_ELEVATED);
    draw_hline(hdc, list_r.x, list_r.right(), hdr_r.bottom() - 1, palette::BORDER_HAIRLINE);
    draw_text(
        hdc,
        Rect::new(hdr_r.x + s(12), hdr_r.y, s(260), hdr_r.h),
        "STUDIO DEVICES & ROOMS",
        fonts.small,
        palette::TEXT_SECONDARY,
        DT_LEFT,
    );
    draw_text(
        hdc,
        Rect::new(hdr_r.right() - s(260), hdr_r.y, s(248), hdr_r.h),
        "Shortcuts: Space Demo | F11 Full | Ctrl+M Compact",
        fonts.small,
        palette::TEXT_MUTED,
        DT_RIGHT,
    );

    let row_h = s(64);
    for (idx, room) in app.rooms.iter().enumerate() {
        let ry = hdr_r.bottom() + (idx as i32) * row_h;
        if ry + row_h > list_r.bottom() {
            break;
        }
        let row_r = Rect::new(list_r.x + 1, ry, list_r.w - 2, row_h);
        if idx % 2 == 1 {
            fill_rect(hdc, row_r, palette::BG_CANVAS);
        }
        draw_hline(hdc, list_r.x, list_r.right(), row_r.bottom() - 1, palette::BORDER_HAIRLINE);

        // Left accent bar for ready synthetic studio
        let strip_col = if room.is_local_synthetic { palette::ACCENT_CYAN } else { palette::BORDER_STRONG };
        fill_rect(hdc, Rect::new(row_r.x, row_r.y + s(8), s(3), row_r.h - s(16)), strip_col);

        let text_w = (row_r.w - s(260)).max(s(120));
        draw_text(
            hdc,
            Rect::new(row_r.x + s(14), row_r.y + s(6), text_w, s(20)),
            room.name,
            fonts.ui_bold,
            palette::TEXT_PRIMARY,
            DT_LEFT,
        );
        draw_text(
            hdc,
            Rect::new(row_r.x + s(14), row_r.y + s(26), text_w, s(16)),
            room.host_summary,
            fonts.small,
            palette::TEXT_SECONDARY,
            DT_LEFT,
        );
        draw_text(
            hdc,
            Rect::new(row_r.x + s(14), row_r.y + s(43), text_w, s(15)),
            room.format_summary,
            fonts.mono,
            palette::TEXT_MUTED,
            DT_LEFT,
        );

        let badge_r = Rect::new(row_r.right() - s(248), row_r.y + s(20), s(120), s(22));
        if room.is_local_synthetic {
            draw_badge(hdc, badge_r, room.status_badge, fonts.small, palette::ACCENT_TEAL_BG, palette::ACCENT_TEAL_BORDER, palette::ACCENT_CYAN);
            let act_r = Rect::new(row_r.right() - s(118), row_r.y + s(18), s(106), s(28));
            draw_button(
                hdc,
                hits,
                act_r,
                "Start Demo",
                fonts.ui_bold,
                palette::ACCENT_TEAL_BG,
                palette::ACCENT_CYAN,
                palette::TEXT_PRIMARY,
                UiAction::StartDemoPlayback,
            );
        } else {
            draw_badge(hdc, badge_r, room.status_badge, fonts.small, palette::DEMO_BADGE_BG, palette::DEMO_BADGE_BORDER, palette::DEMO_BADGE_FG);
            let act_r = Rect::new(row_r.right() - s(118), row_r.y + s(18), s(106), s(28));
            draw_button(
                hdc,
                hits,
                act_r,
                "Offline [DEMO]",
                fonts.small,
                palette::BG_ELEVATED,
                palette::BORDER_HAIRLINE,
                palette::TEXT_MUTED,
                UiAction::TriggerPlaceholderControl("Remote Room Connect"),
            );
        }
    }

    // Optional settings panel on Home screen
    if app.settings_open && layout.settings_popover.is_valid() {
        paint_settings_bar(hdc, fonts, layout.settings_popover, dpi, app, hits);
    }

    // Footer status strip
    fill_rect(hdc, layout.footer_bar, palette::BG_TOPBAR);
    draw_hline(hdc, 0, vw, layout.footer_bar.y, palette::BORDER_HAIRLINE);
    let footer_left = format!(
        "Profile: {} | Decode: {} | Output: {} | {}",
        app.audio_settings.requested_audio_label(),
        if app.audio_settings.force_sw_decode { "Force CPU SW" } else { "Auto D3D11 HW" },
        if app.audio_settings.use_null_audio_ci { "Null Paced (CI)" } else { "WASAPI Shared/Event" },
        app.status_notice
    );
    draw_text(
        hdc,
        Rect::new(s(14), layout.footer_bar.y, vw - s(28), layout.footer_bar.h),
        &footer_left,
        fonts.mono,
        palette::TEXT_SECONDARY,
        DT_LEFT,
    );
}

fn paint_session_screen(
    hdc: HDC,
    fonts: &FontSet,
    vw: i32,
    vh: i32,
    dpi: f32,
    app: &StudioAppState,
    video_child_visible: bool,
    hits: &mut Vec<HitTarget>,
) {
    let layout = compute_session_layout(
        vw,
        vh,
        dpi,
        app.right_panel_open,
        app.compact_mode,
        app.fullscreen,
        app.settings_open,
    );
    let s = |v: i32| scale_px(v, dpi);

    // 1. Thin Top Status Bar
    fill_rect(hdc, layout.top_bar, palette::BG_TOPBAR);
    draw_hline(hdc, 0, vw, layout.top_bar.bottom() - 1, palette::BORDER_HAIRLINE);

    let bh = (layout.top_bar.h - s(10)).max(s(20));
    let by = (layout.top_bar.h - bh) / 2;
    let mut cx = s(8);

    // Back to Rooms
    let back_r = Rect::new(cx, by, s(58), bh);
    draw_button(hdc, hits, back_r, "Rooms", fonts.small, palette::BG_CONTROL, palette::BORDER_HAIRLINE, palette::TEXT_PRIMARY, UiAction::OpenHome);
    cx = back_r.right() + s(6);

    // Transport Route Demo pill (clickable cycle)
    let route_r = Rect::new(cx, by, s(108), bh);
    draw_button(
        hdc,
        hits,
        route_r,
        app.demo_route.label(),
        fonts.small,
        palette::DEMO_BADGE_BG,
        palette::DEMO_BADGE_BORDER,
        palette::DEMO_BADGE_FG,
        UiAction::CycleDemoRoute,
    );
    cx = route_r.right() + s(6);

    // Codec / Integrity demo status pill
    let integ_r = Rect::new(cx, by, s(126), bh);
    draw_button(
        hdc,
        hits,
        integ_r,
        app.audio_settings.demo_integrity.label(),
        fonts.small,
        palette::BG_ELEVATED,
        palette::BORDER_HAIRLINE,
        palette::ACCENT_CYAN,
        UiAction::CycleDemoCodecIntegrity,
    );
    cx = integ_r.right() + s(8);

    // Right-side control buttons
    let mut rx = vw - s(8);
    let fs_r = Rect::new(rx - s(46), by, s(46), bh);
    draw_button(
        hdc,
        hits,
        fs_r,
        if app.fullscreen { "Exit" } else { "Full" },
        fonts.small,
        if app.fullscreen { palette::ACCENT_TEAL_BG } else { palette::BG_CONTROL },
        if app.fullscreen { palette::ACCENT_CYAN } else { palette::BORDER_HAIRLINE },
        palette::TEXT_PRIMARY,
        UiAction::ToggleFullscreen,
    );
    rx = fs_r.x - s(5);

    let panel_r = Rect::new(rx - s(52), by, s(52), bh);
    draw_button(
        hdc,
        hits,
        panel_r,
        "Panel",
        fonts.small,
        if app.right_panel_open && !app.fullscreen { palette::ACCENT_TEAL_BG } else { palette::BG_CONTROL },
        if app.right_panel_open && !app.fullscreen { palette::ACCENT_CYAN } else { palette::BORDER_HAIRLINE },
        palette::TEXT_PRIMARY,
        UiAction::ToggleRightPanel,
    );
    rx = panel_r.x - s(5);

    let cmp_r = Rect::new(rx - s(62), by, s(62), bh);
    draw_button(
        hdc,
        hits,
        cmp_r,
        "Compact",
        fonts.small,
        if app.compact_mode { palette::ACCENT_TEAL_BG } else { palette::BG_CONTROL },
        if app.compact_mode { palette::ACCENT_CYAN } else { palette::BORDER_HAIRLINE },
        palette::TEXT_PRIMARY,
        UiAction::ToggleCompactMode,
    );
    rx = cmp_r.x - s(5);

    let set_r = Rect::new(rx - s(62), by, s(62), bh);
    draw_button(
        hdc,
        hits,
        set_r,
        "Settings",
        fonts.small,
        if app.settings_open { palette::ACCENT_TEAL_BG } else { palette::BG_CONTROL },
        if app.settings_open { palette::ACCENT_CYAN } else { palette::BORDER_HAIRLINE },
        palette::TEXT_PRIMARY,
        UiAction::ToggleSettings,
    );
    rx = set_r.x - s(6);

    let demo_r = Rect::new(rx - s(84), by, s(84), bh);
    let demo_running = app.telemetry.running;
    draw_button(
        hdc,
        hits,
        demo_r,
        if demo_running { "Stop Demo" } else { "Start Demo" },
        fonts.ui_bold,
        if demo_running { palette::MUTE_ACTIVE_BG } else { palette::ACCENT_TEAL_BG },
        if demo_running { palette::MUTE_ACTIVE_FG } else { palette::ACCENT_CYAN },
        palette::TEXT_PRIMARY,
        UiAction::ToggleDemoPlayback,
    );

    // Live FFI Telemetry readout in middle of top bar (RTT / FPS / Decode / Actual Audio)
    let tele_w = (demo_r.x - cx - s(8)).max(0);
    if tele_w > s(120) {
        let actual_audio = if app.telemetry.actual_audio_format.is_empty() {
            format!("req {}", app.audio_settings.requested_audio_label())
        } else {
            format!("act {}", app.telemetry.actual_audio_format)
        };
        let tele_text = if demo_running {
            format!(
                "RTT --ms(demo) | {:.1} FPS | {} dec {:.2}ms ren {:.2}ms | {} | UR {}",
                app.telemetry.achieved_fps,
                app.telemetry.active_decode_path,
                app.telemetry.decode_p50_ms,
                app.telemetry.render_p50_ms,
                actual_audio,
                app.telemetry.steady_underruns
            )
        } else {
            format!(
                "RTT --ms(demo) | IDLE | {} | Press Space or Start Demo",
                actual_audio
            )
        };
        draw_text(
            hdc,
            Rect::new(cx, 0, tele_w, layout.top_bar.h),
            &tele_text,
            fonts.mono,
            palette::TEXT_SECONDARY,
            DT_LEFT,
        );
    }

    // 2. Non-overlapping Docked Settings Strip (when open)
    if app.settings_open && layout.settings_popover.is_valid() {
        paint_settings_bar(hdc, fonts, layout.settings_popover, dpi, app, hits);
    }

    // 3. Central Video Stage (parent draws idle state; live D3D11 child HWND sits cleanly over stage when running)
    if layout.video_stage.is_valid() && !video_child_visible {
        fill_rect(hdc, layout.video_stage, palette::BG_STAGE_IDLE);
        let mid_y = layout.video_stage.y + layout.video_stage.h / 2;
        draw_text(
            hdc,
            Rect::new(layout.video_stage.x + s(20), mid_y - s(28), layout.video_stage.w - s(40), s(24)),
            "Native Windows x64 Video Stage (Child HWND · C ABI v1.0)",
            fonts.title,
            palette::TEXT_PRIMARY,
            DT_CENTER,
        );
        draw_text(
            hdc,
            Rect::new(layout.video_stage.x + s(20), mid_y, layout.video_stage.w - s(40), s(20)),
            "Click \"Start Demo\" or press Space to run local synthetic H.264 + PCM via tailremote_native_viewer.dll",
            fonts.ui,
            palette::TEXT_SECONDARY,
            DT_CENTER,
        );
        if !app.telemetry.last_error.is_empty() {
            draw_text(
                hdc,
                Rect::new(layout.video_stage.x + s(20), mid_y + s(26), layout.video_stage.w - s(40), s(20)),
                &app.telemetry.last_error,
                fonts.mono,
                palette::MUTE_ACTIVE_FG,
                DT_CENTER,
            );
        }
    }

    // 4. Collapsible Right Panel (Participants / Camera / Control Request / Chat)
    if layout.right_panel_visible && layout.right_panel.is_valid() {
        paint_right_panel(hdc, fonts, layout.right_panel, dpi, app, hits);
    }

    // 5. Bottom Independent Studio Mixer
    if layout.mixer_bar.is_valid() {
        paint_mixer_bar(hdc, fonts, layout.mixer_bar, layout.mixer_compact, dpi, app, hits);
    }
}

fn paint_settings_bar(
    hdc: HDC,
    fonts: &FontSet,
    r: Rect,
    dpi: f32,
    app: &StudioAppState,
    hits: &mut Vec<HitTarget>,
) {
    let s = |v: i32| scale_px(v, dpi);
    fill_rect(hdc, r, palette::BG_ELEVATED);
    draw_hline(hdc, r.x, r.right(), r.bottom() - 1, palette::ACCENT_TEAL_BORDER);

    let pad = s(10);
    let bh = s(22);
    let row1_y = r.y + s(8);
    let row2_y = r.y + s(38);
    let row3_y = r.y + s(70);

    // Row 1: Audio Source, Output, and Decode Mode
    let out_dev = if app.telemetry.audio_device_name.is_empty() {
        if app.audio_settings.use_null_audio_ci { "Null Paced (CI Only)" } else { "Default WASAPI Shared/Event" }
    } else {
        app.telemetry.audio_device_name.as_str()
    };
    let row1_txt = format!("Source: {}  |  Output: {}", app.audio_settings.source_name, out_dev);
    draw_text(hdc, Rect::new(r.x + pad, row1_y, r.w - s(240), bh), &row1_txt, fonts.small, palette::TEXT_PRIMARY, DT_LEFT);

    let dec_r = Rect::new(r.right() - s(220), row1_y, s(142), bh);
    draw_button(
        hdc,
        hits,
        dec_r,
        if app.audio_settings.force_sw_decode { "Decode: CPU SW" } else { "Decode: Auto D3D11" },
        fonts.small,
        palette::BG_CONTROL,
        palette::BORDER_STRONG,
        palette::ACCENT_CYAN,
        UiAction::ToggleForceSwDecode,
    );
    let close_r = Rect::new(r.right() - s(70), row1_y, s(60), bh);
    draw_button(hdc, hits, close_r, "Close", fonts.small, palette::BG_CONTROL, palette::BORDER_HAIRLINE, palette::TEXT_SECONDARY, UiAction::ToggleSettings);

    // Row 2: Sample Rate (44.1 / 48), Bit Depth (16 / 24), Codec Target (PCM / Opus / Hybrid), Apply
    let mut x = r.x + pad;
    draw_text(hdc, Rect::new(x, row2_y, s(42), bh), "Rate:", fonts.small, palette::TEXT_SECONDARY, DT_LEFT);
    x += s(42);
    for &(rate, lbl) in &[(44100u32, "44.1k"), (48000u32, "48k")] {
        let active = app.audio_settings.sample_rate == rate;
        let br = Rect::new(x, row2_y, s(48), bh);
        draw_button(
            hdc,
            hits,
            br,
            lbl,
            fonts.mono,
            if active { palette::ACCENT_TEAL_BG } else { palette::BG_CONTROL },
            if active { palette::ACCENT_CYAN } else { palette::BORDER_HAIRLINE },
            palette::TEXT_PRIMARY,
            UiAction::SetSampleRate(rate),
        );
        x = br.right() + s(4);
    }

    x += s(8);
    draw_text(hdc, Rect::new(x, row2_y, s(42), bh), "Bits:", fonts.small, palette::TEXT_SECONDARY, DT_LEFT);
    x += s(40);
    for &(bits, lbl) in &[(16u16, "16b"), (24u16, "24b")] {
        let active = app.audio_settings.bit_depth == bits;
        let br = Rect::new(x, row2_y, s(40), bh);
        draw_button(
            hdc,
            hits,
            br,
            lbl,
            fonts.mono,
            if active { palette::ACCENT_TEAL_BG } else { palette::BG_CONTROL },
            if active { palette::ACCENT_CYAN } else { palette::BORDER_HAIRLINE },
            palette::TEXT_PRIMARY,
            UiAction::SetBitDepth(bits),
        );
        x = br.right() + s(4);
    }

    x += s(8);
    draw_text(hdc, Rect::new(x, row2_y, s(44), bh), "Mode:", fonts.small, palette::TEXT_SECONDARY, DT_LEFT);
    x += s(44);
    for &(codec, lbl) in &[
        (AudioCodecTarget::Pcm, "PCM"),
        (AudioCodecTarget::Opus, "Opus [D]"),
        (AudioCodecTarget::Hybrid, "Hybrid [D]"),
    ] {
        let active = app.audio_settings.codec_target == codec;
        let bw = if codec == AudioCodecTarget::Pcm { s(44) } else { s(68) };
        let br = Rect::new(x, row2_y, bw, bh);
        draw_button(
            hdc,
            hits,
            br,
            lbl,
            fonts.small,
            if active { palette::ACCENT_TEAL_BG } else { palette::BG_CONTROL },
            if active { palette::ACCENT_CYAN } else { palette::BORDER_HAIRLINE },
            palette::TEXT_PRIMARY,
            UiAction::SetCodecTarget(codec),
        );
        x = br.right() + s(4);
    }

    let apply_r = Rect::new(r.right() - s(136), row2_y, s(126), bh);
    draw_button(
        hdc,
        hits,
        apply_r,
        if app.settings_dirty_restart { "Apply & Restart*" } else { "Apply & Restart" },
        fonts.small,
        palette::ACCENT_TEAL_BG,
        palette::ACCENT_CYAN,
        palette::TEXT_PRIMARY,
        UiAction::ApplyAudioSettingsAndRestart,
    );

    // Row 3: Requested vs Actual + Demo transport codec statuses
    let actual_fmt = if app.telemetry.actual_audio_format.is_empty() {
        "Not started yet".to_string()
    } else {
        format!("{} (mix: {})", app.telemetry.actual_audio_format, app.telemetry.audio_mix_format)
    };
    let row3_txt = format!(
        "Requested: {} | Actual FFI: {} | Demo Hybrid Status: {}",
        app.audio_settings.requested_audio_label(),
        actual_fmt,
        app.audio_settings.demo_integrity.label()
    );
    draw_text(hdc, Rect::new(r.x + pad, row3_y, r.w - pad * 2, bh), &row3_txt, fonts.mono, palette::TEXT_SECONDARY, DT_LEFT);
}

fn paint_right_panel(
    hdc: HDC,
    fonts: &FontSet,
    r: Rect,
    dpi: f32,
    app: &StudioAppState,
    hits: &mut Vec<HitTarget>,
) {
    let s = |v: i32| scale_px(v, dpi);
    fill_rect(hdc, r, palette::BG_SURFACE);
    draw_vline(hdc, r.x, r.y, r.bottom(), palette::BORDER_HAIRLINE);

    // Tabs: People | Chat
    let tab_h = s(30);
    let half_w = r.w / 2;
    let p_tab = Rect::new(r.x + 1, r.y, half_w - 1, tab_h);
    let c_tab = Rect::new(r.x + half_w, r.y, r.w - half_w, tab_h);

    draw_button(
        hdc,
        hits,
        p_tab,
        "People (DEMO)",
        fonts.small,
        if app.right_tab == RightPanelTab::Participants { palette::BG_ELEVATED } else { palette::BG_SURFACE },
        palette::BORDER_HAIRLINE,
        if app.right_tab == RightPanelTab::Participants { palette::ACCENT_CYAN } else { palette::TEXT_SECONDARY },
        UiAction::SelectRightTab(RightPanelTab::Participants),
    );
    draw_button(
        hdc,
        hits,
        c_tab,
        "Chat (DEMO)",
        fonts.small,
        if app.right_tab == RightPanelTab::Chat { palette::BG_ELEVATED } else { palette::BG_SURFACE },
        palette::BORDER_HAIRLINE,
        if app.right_tab == RightPanelTab::Chat { palette::ACCENT_CYAN } else { palette::TEXT_SECONDARY },
        UiAction::SelectRightTab(RightPanelTab::Chat),
    );

    let body = Rect::new(r.x + s(10), r.y + tab_h + s(8), r.w - s(20), (r.h - tab_h - s(16)).max(0));
    let mut y = body.y;

    match app.right_tab {
        RightPanelTab::Participants => {
            // Camera placeholder box (clearly marked disabled/demo, no capture)
            let cam_h = s(68);
            if y + cam_h < body.bottom() {
                let cam_r = Rect::new(body.x, y, body.w, cam_h);
                fill_rect(hdc, cam_r, palette::BG_CANVAS);
                draw_border(hdc, cam_r, palette::BORDER_HAIRLINE);
                draw_text(hdc, Rect::new(cam_r.x + s(8), cam_r.y + s(14), cam_r.w - s(16), s(18)), "Camera Feed [DEMO]", fonts.ui_bold, palette::TEXT_SECONDARY, DT_CENTER);
                draw_text(hdc, Rect::new(cam_r.x + s(8), cam_r.y + s(34), cam_r.w - s(16), s(16)), "Disabled — no webcam capture", fonts.small, palette::TEXT_MUTED, DT_CENTER);
                y = cam_r.bottom() + s(8);
            }

            // Placeholder action buttons: Camera Toggle & Request Control
            let btn_h = s(24);
            if y + btn_h * 2 + s(12) < body.bottom() {
                let cam_btn = Rect::new(body.x, y, body.w, btn_h);
                draw_button(hdc, hits, cam_btn, "Camera: Off [DEMO · Disabled]", fonts.small, palette::BG_ELEVATED, palette::BORDER_HAIRLINE, palette::TEXT_MUTED, UiAction::TriggerPlaceholderControl("Camera Toggle"));
                y = cam_btn.bottom() + s(5);

                let ctrl_btn = Rect::new(body.x, y, body.w, btn_h);
                draw_button(hdc, hits, ctrl_btn, "Request Control [DEMO · Offline]", fonts.small, palette::BG_ELEVATED, palette::BORDER_HAIRLINE, palette::TEXT_MUTED, UiAction::TriggerPlaceholderControl("Request Control"));
                y = ctrl_btn.bottom() + s(10);
            }

            // Participants roster (DEMO)
            draw_text(hdc, Rect::new(body.x, y, body.w, s(16)), "PARTICIPANTS (DEMO)", fonts.small, palette::TEXT_MUTED, DT_LEFT);
            y += s(18);
            for &(name, role) in &[("You (Local Shell)", "Viewer · FFI"), ("Host (Cubase 14)", "DEMO Offline"), ("Guest Producer", "DEMO Offline")] {
                if y + s(22) > body.bottom() - s(92) {
                    break;
                }
                let row = Rect::new(body.x, y, body.w, s(22));
                fill_rect(hdc, row, palette::BG_ELEVATED);
                draw_border(hdc, row, palette::BORDER_HAIRLINE);
                draw_text(hdc, Rect::new(row.x + s(6), row.y, row.w / 2, row.h), name, fonts.small, palette::TEXT_PRIMARY, DT_LEFT);
                draw_text(hdc, Rect::new(row.x + row.w / 2, row.y, row.w / 2 - s(6), row.h), role, fonts.small, palette::TEXT_MUTED, DT_RIGHT);
                y += s(25);
            }
        }
        RightPanelTab::Chat => {
            draw_text(hdc, Rect::new(body.x, y, body.w, s(16)), "SESSION LOG (DEMO)", fonts.small, palette::TEXT_MUTED, DT_LEFT);
            y += s(20);
            for line in &[
                "[sys] Transport offline (local shell).",
                "[sys] Native DLL bound to child HWND.",
                "[sys] Chat input disabled until QUIC.",
            ] {
                if y + s(18) > body.bottom() - s(110) {
                    break;
                }
                draw_text(hdc, Rect::new(body.x, y, body.w, s(18)), line, fonts.small, palette::TEXT_SECONDARY, DT_LEFT);
                y += s(20);
            }
            let inp_y = (body.bottom() - s(112)).max(y + s(6));
            if inp_y + s(24) < body.bottom() - s(82) {
                let inp_r = Rect::new(body.x, inp_y, body.w, s(24));
                fill_rect(hdc, inp_r, palette::BG_CANVAS);
                draw_border(hdc, inp_r, palette::BORDER_HAIRLINE);
                draw_text(hdc, inp_r.inset(s(4)), "Chat disabled [DEMO]", fonts.small, palette::TEXT_MUTED, DT_LEFT);
            }
        }
    }

    // Live FFI & Process Diagnostics footer pinned at bottom of right panel
    let diag_h = s(82);
    if body.h >= diag_h + s(24) {
        let diag_r = Rect::new(body.x, body.bottom() - diag_h, body.w, diag_h);
        fill_rect(hdc, diag_r, palette::BG_CANVAS);
        draw_border(hdc, diag_r, palette::BORDER_HAIRLINE);
        let gpu = if app.telemetry.gpu_adapter.is_empty() { "Idle" } else { app.telemetry.gpu_adapter.as_str() };
        let l1 = format!("GPU: {}", gpu);
        let l2 = format!("CPU {:.1}% | RAM {:.1} MB", app.telemetry.cpu_percent, app.telemetry.working_set_mb);
        let l3 = format!("Frames {} | Aud {}", app.telemetry.frames_rendered, app.telemetry.audio_frames_rendered);
        let l4 = format!(
            "HW Verified: {} | UR {}",
            if app.telemetry.physical_hw_verified { "YES" } else { "NO" },
            app.telemetry.steady_underruns
        );
        draw_text(hdc, Rect::new(diag_r.x + s(6), diag_r.y + s(4), diag_r.w - s(12), s(17)), &l1, fonts.mono, palette::TEXT_SECONDARY, DT_LEFT);
        draw_text(hdc, Rect::new(diag_r.x + s(6), diag_r.y + s(22), diag_r.w - s(12), s(17)), &l2, fonts.mono, palette::TEXT_SECONDARY, DT_LEFT);
        draw_text(hdc, Rect::new(diag_r.x + s(6), diag_r.y + s(40), diag_r.w - s(12), s(17)), &l3, fonts.mono, palette::TEXT_SECONDARY, DT_LEFT);
        draw_text(
            hdc,
            Rect::new(diag_r.x + s(6), diag_r.y + s(58), diag_r.w - s(12), s(17)),
            &l4,
            fonts.mono,
            if app.telemetry.physical_hw_verified { palette::METER_GREEN } else { palette::DEMO_BADGE_FG },
            DT_LEFT,
        );
    }
}

fn paint_mixer_bar(
    hdc: HDC,
    fonts: &FontSet,
    r: Rect,
    compact: bool,
    dpi: f32,
    app: &StudioAppState,
    hits: &mut Vec<HitTarget>,
) {
    let s = |v: i32| scale_px(v, dpi);
    fill_rect(hdc, r, palette::BG_SURFACE);
    draw_hline(hdc, r.x, r.right(), r.y, palette::BORDER_HAIRLINE);

    let count = app.channels.len().max(1) as i32;
    let pad = s(8);
    let gap = s(6);
    let usable_w = (r.w - pad * 2 - gap * (count - 1)).max(count * s(60));
    let strip_w = usable_w / count;

    for (idx, ch) in app.channels.iter().enumerate() {
        let sx = r.x + pad + (idx as i32) * (strip_w + gap);
        let strip_r = Rect::new(sx, r.y + s(6), strip_w, r.h - s(12));
        fill_rect(hdc, strip_r, palette::BG_ELEVATED);
        draw_border(
            hdc,
            strip_r,
            if ch.is_live_ffi { palette::BORDER_STRONG } else { palette::BORDER_HAIRLINE },
        );

        let inner = strip_r.inset(s(6));
        if compact {
            // Slim single-row compact strip for 1280x800 compact mode
            draw_text(hdc, Rect::new(inner.x, inner.y, inner.w - s(56), s(16)), ch.name, fonts.ui_bold, palette::TEXT_PRIMARY, DT_LEFT);
            let tag_r = Rect::new(inner.right() - s(48), inner.y, s(48), s(16));
            if ch.is_live_ffi {
                draw_badge(hdc, tag_r, "LIVE", fonts.small, palette::ACCENT_TEAL_BG, palette::ACCENT_TEAL_BORDER, palette::ACCENT_CYAN);
            } else {
                draw_badge(hdc, tag_r, "DEMO", fonts.small, palette::DEMO_BADGE_BG, palette::DEMO_BADGE_BORDER, palette::DEMO_BADGE_FG);
            }

            let row2_y = inner.y + s(20);
            let m_r = Rect::new(inner.x, row2_y, s(24), s(20));
            draw_button(
                hdc,
                hits,
                m_r,
                "M",
                fonts.small,
                if ch.muted { palette::MUTE_ACTIVE_BG } else { palette::BG_CONTROL },
                if ch.muted { palette::MUTE_ACTIVE_FG } else { palette::BORDER_HAIRLINE },
                if ch.muted { palette::MUTE_ACTIVE_FG } else { palette::TEXT_PRIMARY },
                UiAction::ToggleMute(idx),
            );
            let mut next_x = m_r.right() + s(4);
            if ch.kind != ChannelKind::Monitor {
                let s_r = Rect::new(next_x, row2_y, s(24), s(20));
                draw_button(
                    hdc,
                    hits,
                    s_r,
                    "S",
                    fonts.small,
                    if ch.solo { palette::SOLO_ACTIVE_BG } else { palette::BG_CONTROL },
                    if ch.solo { palette::SOLO_ACTIVE_FG } else { palette::BORDER_HAIRLINE },
                    if ch.solo { palette::SOLO_ACTIVE_FG } else { palette::TEXT_PRIMARY },
                    UiAction::ToggleSolo(idx),
                );
                next_x = s_r.right() + s(6);
            }
            let meter_r = Rect::new(next_x, row2_y + s(3), (inner.right() - next_x).max(s(24)), s(14));
            paint_horizontal_stereo_meter(hdc, meter_r, ch.meter.norm_l(), ch.meter.norm_r());
            continue;
        }

        // Standard studio mixer channel strip: Title + Badge, Stereo dBFS Meter, Gain Slider, Mute/Solo
        draw_text(hdc, Rect::new(inner.x, inner.y, inner.w - s(52), s(18)), ch.name, fonts.ui_bold, palette::TEXT_PRIMARY, DT_LEFT);
        let badge_r = Rect::new(inner.right() - s(48), inner.y + s(1), s(48), s(16));
        if ch.is_live_ffi {
            draw_badge(hdc, badge_r, "LIVE", fonts.small, palette::ACCENT_TEAL_BG, palette::ACCENT_TEAL_BORDER, palette::ACCENT_CYAN);
        } else {
            draw_badge(hdc, badge_r, "DEMO", fonts.small, palette::DEMO_BADGE_BG, palette::DEMO_BADGE_BORDER, palette::DEMO_BADGE_FG);
        }

        draw_text(hdc, Rect::new(inner.x, inner.y + s(19), inner.w, s(15)), ch.subtitle, fonts.small, palette::TEXT_MUTED, DT_LEFT);

        // Stereo dBFS horizontal meters (L and R bars + numeric dBFS readout)
        let meter_y = inner.y + s(38);
        let meter_r = Rect::new(inner.x, meter_y, inner.w, s(22));
        paint_horizontal_stereo_meter(hdc, meter_r, ch.meter.norm_l(), ch.meter.norm_r());

        let db_txt = if ch.meter.peak_l_db <= -71.5 && ch.meter.peak_r_db <= -71.5 {
            "-inf dBFS".to_string()
        } else {
            format!("L {:.1} / R {:.1} dBFS", ch.meter.peak_l_db, ch.meter.peak_r_db)
        };
        draw_text(hdc, Rect::new(inner.x, meter_r.bottom() + s(3), inner.w, s(15)), &db_txt, fonts.mono, palette::TEXT_SECONDARY, DT_LEFT);

        // Interactive horizontal gain slider (-60..+6 dB)
        let slider_y = meter_r.bottom() + s(23);
        let track_r = Rect::new(inner.x, slider_y, (inner.w - s(54)).max(s(40)), s(16));
        fill_rect(hdc, track_r, palette::METER_BG);
        draw_border(hdc, track_r, palette::BORDER_HAIRLINE);
        let norm_g = ((ch.gain_db + 60.0) / 66.0).clamp(0.0, 1.0);
        let fill_w = ((track_r.w - 2) as f32 * norm_g).round() as i32;
        if fill_w > 0 {
            fill_rect(
                hdc,
                Rect::new(track_r.x + 1, track_r.y + 1, fill_w, track_r.h - 2),
                if ch.muted { palette::BORDER_STRONG } else { palette::ACCENT_TEAL_BORDER },
            );
        }
        // Thumb marker
        let thumb_x = (track_r.x + fill_w).clamp(track_r.x + 1, track_r.right() - s(4));
        fill_rect(hdc, Rect::new(thumb_x, track_r.y, s(3), track_r.h), palette::ACCENT_CYAN);
        hits.push(HitTarget {
            rect: track_r,
            kind: HitKind::GainSlider { channel_idx: idx, track_rect: track_r },
        });

        let gain_lbl = if ch.gain_db <= -59.5 { "-inf".to_string() } else { format!("{:+.1}dB", ch.gain_db) };
        draw_text(hdc, Rect::new(track_r.right() + s(4), slider_y, s(50), s(16)), &gain_lbl, fonts.mono, palette::TEXT_PRIMARY, DT_RIGHT);

        // Bottom Mute / Solo controls
        let btn_y = (inner.bottom() - s(24)).max(slider_y + s(22));
        let m_r = Rect::new(inner.x, btn_y, s(42), s(22));
        draw_button(
            hdc,
            hits,
            m_r,
            "Mute",
            fonts.small,
            if ch.muted { palette::MUTE_ACTIVE_BG } else { palette::BG_CONTROL },
            if ch.muted { palette::MUTE_ACTIVE_FG } else { palette::BORDER_HAIRLINE },
            if ch.muted { palette::MUTE_ACTIVE_FG } else { palette::TEXT_PRIMARY },
            UiAction::ToggleMute(idx),
        );
        if ch.kind != ChannelKind::Monitor {
            let s_r = Rect::new(m_r.right() + s(5), btn_y, s(40), s(22));
            draw_button(
                hdc,
                hits,
                s_r,
                "Solo",
                fonts.small,
                if ch.solo { palette::SOLO_ACTIVE_BG } else { palette::BG_CONTROL },
                if ch.solo { palette::SOLO_ACTIVE_FG } else { palette::BORDER_HAIRLINE },
                if ch.solo { palette::SOLO_ACTIVE_FG } else { palette::TEXT_PRIMARY },
                UiAction::ToggleSolo(idx),
            );
        }
    }
}

fn paint_horizontal_stereo_meter(hdc: HDC, r: Rect, norm_l: f32, norm_r: f32) {
    if !r.is_valid() {
        return;
    }
    fill_rect(hdc, r, palette::METER_BG);
    draw_border(hdc, r, palette::BORDER_HAIRLINE);

    let inner = r.inset(2);
    if !inner.is_valid() {
        return;
    }
    let gap = 2.min(inner.h / 4);
    let bar_h = ((inner.h - gap) / 2).max(2);
    let bar_l = Rect::new(inner.x, inner.y, inner.w, bar_h);
    let bar_r = Rect::new(inner.x, inner.y + bar_h + gap, inner.w, bar_h);

    paint_meter_bar(hdc, bar_l, norm_l);
    paint_meter_bar(hdc, bar_r, norm_r);
}

fn paint_meter_bar(hdc: HDC, r: Rect, norm: f32) {
    let total_w = ((r.w as f32) * norm.clamp(0.0, 1.0)).round() as i32;
    if total_w <= 0 {
        return;
    }
    // 0..83% (-72..-12 dBFS): green, 83..96% (-12..-3 dBFS): amber, 96..100% (-3..0 dBFS): red
    let green_lim = ((r.w as f32) * 0.83).round() as i32;
    let amber_lim = ((r.w as f32) * 0.96).round() as i32;

    let g_w = total_w.min(green_lim);
    if g_w > 0 {
        fill_rect(hdc, Rect::new(r.x, r.y, g_w, r.h), palette::METER_GREEN);
    }
    if total_w > green_lim {
        let a_w = (total_w - green_lim).min(amber_lim - green_lim);
        if a_w > 0 {
            fill_rect(hdc, Rect::new(r.x + green_lim, r.y, a_w, r.h), palette::METER_AMBER);
        }
    }
    if total_w > amber_lim {
        let red_w = total_w - amber_lim;
        if red_w > 0 {
            fill_rect(hdc, Rect::new(r.x + amber_lim, r.y, red_w, r.h), palette::METER_RED);
        }
    }
}

/// Captures the live top-level studio shell window into an uncompressed 24-bit BMP file
/// (converted to PNG in CI without needing any external Rust image crates).
pub fn capture_window_bmp(hwnd: HWND, path: &str) -> Result<(u32, u32), String> {
    if hwnd.is_null() {
        return Err("NULL hwnd".to_string());
    }
    unsafe {
        let mut rc = RECT::default();
        if GetClientRect(hwnd, &mut rc) == 0 {
            return Err("GetClientRect failed".to_string());
        }
        let w = (rc.right - rc.left).max(1);
        let h = (rc.bottom - rc.top).max(1);

        let wnd_dc = GetDC(hwnd);
        if wnd_dc.is_null() {
            return Err("GetDC failed".to_string());
        }
        let mem_dc = CreateCompatibleDC(wnd_dc);
        let bmp = CreateCompatibleBitmap(wnd_dc, w, h);
        let old = SelectObject(mem_dc, bmp);

        let mut ok = PrintWindow(hwnd, mem_dc, PW_RENDERFULLCONTENT);
        if ok == 0 {
            ok = PrintWindow(hwnd, mem_dc, 0);
        }
        if ok == 0 {
            BitBlt(mem_dc, 0, 0, w, h, wnd_dc, 0, 0, SRCCOPY);
        }

        let row_stride = ((w * 3 + 3) & !3) as usize;
        let pixel_bytes = row_stride * (h as usize);
        let mut pixels = vec![0u8; pixel_bytes];

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: h, // bottom-up standard BMP
                biPlanes: 1,
                biBitCount: 24,
                biCompression: BI_RGB,
                biSizeImage: pixel_bytes as u32,
                ..Default::default()
            },
            bmiColors: [0],
        };

        let lines = GetDIBits(
            mem_dc,
            bmp,
            0,
            h as u32,
            pixels.as_mut_ptr() as *mut _,
            &mut bmi,
            DIB_RGB_COLORS,
        );

        SelectObject(mem_dc, old);
        DeleteObject(bmp);
        DeleteDC(mem_dc);
        ReleaseDC(hwnd, wnd_dc);

        if lines == 0 {
            return Err("GetDIBits failed".to_string());
        }

        let file_size = (14 + 40 + pixel_bytes) as u32;
        let mut header = [0u8; 54];
        header[0] = b'B';
        header[1] = b'M';
        header[2..6].copy_from_slice(&file_size.to_le_bytes());
        header[10..14].copy_from_slice(&54u32.to_le_bytes());
        header[14..18].copy_from_slice(&40u32.to_le_bytes());
        header[18..22].copy_from_slice(&w.to_le_bytes());
        header[22..26].copy_from_slice(&h.to_le_bytes());
        header[26..28].copy_from_slice(&1u16.to_le_bytes());
        header[28..30].copy_from_slice(&24u16.to_le_bytes());
        header[34..38].copy_from_slice(&(pixel_bytes as u32).to_le_bytes());

        let mut f = File::create(path).map_err(|e| format!("create bmp failed: {e}"))?;
        f.write_all(&header).map_err(|e| format!("write header failed: {e}"))?;
        f.write_all(&pixels).map_err(|e| format!("write pixels failed: {e}"))?;
        Ok((w as u32, h as u32))
    }
}
