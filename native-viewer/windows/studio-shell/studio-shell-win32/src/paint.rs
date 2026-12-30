// TailRemote Native Studio Shell v2 — Clean Native GDI Renderer, Icons & Exact Screenshot Capture
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).

use crate::win32_sys::*;
use std::fs::File;
use std::io::Write;
use studio_ui_core::layout::{
    compute_home_layout, compute_preflight_layout, compute_session_layout, Rect,
};
use studio_ui_core::model::{
    AudioCodecMode, HomeFocusTarget, ScreenMode, SettingsTab, SidebarTab, StudioAppState, UiAction,
};
use studio_ui_core::theme::{palette, scale_px, Rgb, TypographyMetrics};

#[derive(Clone, Copy, Debug)]
pub enum HitKind {
    Action(UiAction),
    FocusJoinInput,
    SourceGainSlider { source_id: u32, track_rect: Rect },
}

#[derive(Clone, Copy, Debug)]
pub struct HitTarget {
    pub rect: Rect,
    pub kind: HitKind,
}

struct FontSet {
    heading: HFONT,
    subheading: HFONT,
    body: HFONT,
    body_bold: HFONT,
    caption: HFONT,
    mono: HFONT,
}

impl FontSet {
    fn create(dpi_scale: f32) -> Self {
        let tm = TypographyMetrics::for_dpi(dpi_scale);
        let segoe = to_wide_null("Segoe UI");
        let consolas = to_wide_null("Consolas");
        unsafe {
            Self {
                heading: CreateFontW(-tm.heading_px, 0, 0, 0, FW_SEMIBOLD, 0, 0, 0, 0, 0, 0, CLEARTYPE_QUALITY, 0, segoe.as_ptr()),
                subheading: CreateFontW(-tm.subheading_px, 0, 0, 0, FW_SEMIBOLD, 0, 0, 0, 0, 0, 0, CLEARTYPE_QUALITY, 0, segoe.as_ptr()),
                body: CreateFontW(-tm.body_px, 0, 0, 0, FW_NORMAL, 0, 0, 0, 0, 0, 0, CLEARTYPE_QUALITY, 0, segoe.as_ptr()),
                body_bold: CreateFontW(-tm.body_px, 0, 0, 0, FW_SEMIBOLD, 0, 0, 0, 0, 0, 0, CLEARTYPE_QUALITY, 0, segoe.as_ptr()),
                caption: CreateFontW(-tm.caption_px, 0, 0, 0, FW_NORMAL, 0, 0, 0, 0, 0, 0, CLEARTYPE_QUALITY, 0, segoe.as_ptr()),
                mono: CreateFontW(-tm.mono_px, 0, 0, 0, FW_NORMAL, 0, 0, 0, 0, 0, 0, CLEARTYPE_QUALITY, 0, consolas.as_ptr()),
            }
        }
    }
}

impl Drop for FontSet {
    fn drop(&mut self) {
        unsafe {
            for f in [self.heading, self.subheading, self.body, self.body_bold, self.caption, self.mono] {
                if !f.is_null() {
                    DeleteObject(f);
                }
            }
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

fn draw_text_wrapped(hdc: HDC, r: Rect, text: &str, font: HFONT, color: Rgb, align: u32) {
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
            align | DT_WORDBREAK | DT_NOPREFIX,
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

fn draw_pill(hdc: HDC, r: Rect, label: &str, font: HFONT, bg: Rgb, border: Rgb, fg: Rgb) {
    fill_rect(hdc, r, bg);
    draw_border(hdc, r, border);
    draw_text(hdc, r.inset(2), label, font, fg, DT_CENTER);
}

#[derive(Clone, Copy)]
enum ToolbarIcon {
    Share,
    Mic,
    Camera,
    Mixer,
    Invite,
    Settings,
    End,
}

fn draw_toolbar_icon(hdc: HDC, cx: i32, cy: i32, sz: i32, icon: ToolbarIcon, color: Rgb) {
    let half = (sz / 2).max(4);
    unsafe {
        let pen = CreatePen(PS_SOLID, 1, color.to_colorref());
        let old = SelectObject(hdc, pen);
        let mut pt = POINT::default();
        match icon {
            ToolbarIcon::Share => {
                // Monitor frame + upward arrow
                let r = Rect::new(cx - half, cy - half + 1, half * 2, (half * 2) - 4);
                draw_border(hdc, r, color);
                MoveToEx(hdc, cx, cy + 2, &mut pt);
                LineTo(hdc, cx, cy - half + 3);
                MoveToEx(hdc, cx - 3, cy - half + 6, &mut pt);
                LineTo(hdc, cx, cy - half + 3);
                LineTo(hdc, cx + 3, cy - half + 6);
            }
            ToolbarIcon::Mic => {
                let r = Rect::new(cx - 3, cy - half, 6, half + 2);
                draw_border(hdc, r, color);
                MoveToEx(hdc, cx - 5, cy, &mut pt);
                LineTo(hdc, cx - 5, cy + 3);
                LineTo(hdc, cx + 5, cy + 3);
                LineTo(hdc, cx + 5, cy);
                MoveToEx(hdc, cx, cy + 3, &mut pt);
                LineTo(hdc, cx, cy + half);
            }
            ToolbarIcon::Camera => {
                let body = Rect::new(cx - half, cy - half + 2, half + 3, (half * 2) - 4);
                draw_border(hdc, body, color);
                MoveToEx(hdc, body.right(), cy - 2, &mut pt);
                LineTo(hdc, cx + half, cy - 4);
                LineTo(hdc, cx + half, cy + 4);
                LineTo(hdc, body.right(), cy + 2);
            }
            ToolbarIcon::Mixer => {
                // Three vertical fader tracks + knobs
                for (dx, ky) in [(-4, -1), (0, 2), (4, -2)] {
                    MoveToEx(hdc, cx + dx, cy - half, &mut pt);
                    LineTo(hdc, cx + dx, cy + half);
                    fill_rect(hdc, Rect::new(cx + dx - 1, cy + ky - 1, 3, 3), color);
                }
            }
            ToolbarIcon::Invite => {
                // Person head + plus
                draw_border(hdc, Rect::new(cx - 5, cy - half, 6, 6), color);
                MoveToEx(hdc, cx - 7, cy + half, &mut pt);
                LineTo(hdc, cx - 7, cy + 2);
                LineTo(hdc, cx + 2, cy + 2);
                LineTo(hdc, cx + 2, cy + half);
                MoveToEx(hdc, cx + 4, cy - 2, &mut pt);
                LineTo(hdc, cx + 8, cy - 2);
                MoveToEx(hdc, cx + 6, cy - 4, &mut pt);
                LineTo(hdc, cx + 6, cy + 1);
            }
            ToolbarIcon::Settings => {
                // Clean octagonal gear ring + center dot
                draw_border(hdc, Rect::new(cx - half + 1, cy - half + 1, (half - 1) * 2, (half - 1) * 2), color);
                draw_border(hdc, Rect::new(cx - 2, cy - 2, 4, 4), color);
            }
            ToolbarIcon::End => {
                // Crisp X exit mark
                MoveToEx(hdc, cx - half + 2, cy - half + 2, &mut pt);
                LineTo(hdc, cx + half - 1, cy + half - 1);
                MoveToEx(hdc, cx + half - 2, cy - half + 2, &mut pt);
                LineTo(hdc, cx - half + 1, cy + half - 1);
            }
        }
        SelectObject(hdc, old);
        DeleteObject(pen);
    }
}

fn draw_brand_mark(hdc: HDC, x: i32, y: i32, size: i32) {
    let bw = (size / 4).max(3);
    let gap = (size / 6).max(2);
    fill_rect(hdc, Rect::new(x, y, bw, size), palette::ACCENT_CYAN);
    fill_rect(hdc, Rect::new(x + bw + gap, y + size / 4, bw, (size * 3) / 4), palette::TEXT_PRIMARY);
    fill_rect(hdc, Rect::new(x + (bw + gap) * 2, y + size / 2, bw, size / 2), palette::TEXT_MUTED);
}

fn run_double_buffered<F: FnOnce(HDC, &FontSet, &mut Vec<HitTarget>)>(
    target_hdc: HDC,
    w: i32,
    h: i32,
    dpi: f32,
    draw_fn: F,
) -> Vec<HitTarget> {
    let mut hits = Vec::with_capacity(48);
    if w <= 0 || h <= 0 {
        return hits;
    }
    unsafe {
        let mem_dc = CreateCompatibleDC(target_hdc);
        let mem_bmp = CreateCompatibleBitmap(target_hdc, w, h);
        let old = SelectObject(mem_dc, mem_bmp);
        let fonts = FontSet::create(dpi);
        fill_rect(mem_dc, Rect::new(0, 0, w, h), palette::BG_CANVAS);
        draw_fn(mem_dc, &fonts, &mut hits);
        BitBlt(target_hdc, 0, 0, w, h, mem_dc, 0, 0, SRCCOPY);
        SelectObject(mem_dc, old);
        DeleteObject(mem_bmp);
        DeleteDC(mem_dc);
    }
    hits
}

pub fn paint_main_window(
    target_hdc: HDC,
    vw: i32,
    vh: i32,
    dpi: f32,
    app: &StudioAppState,
    video_child_visible: bool,
    video_track_stopped: bool,
) -> Vec<HitTarget> {
    run_double_buffered(target_hdc, vw, vh, dpi, |hdc, fonts, hits| match app.screen {
        ScreenMode::Home => paint_home(hdc, fonts, vw, vh, dpi, app, hits),
        ScreenMode::Preflight => paint_preflight(hdc, fonts, vw, vh, dpi, app, hits),
        ScreenMode::Session => paint_session(hdc, fonts, vw, vh, dpi, app, video_child_visible, video_track_stopped, hits),
    })
}

fn paint_home(
    hdc: HDC,
    fonts: &FontSet,
    vw: i32,
    vh: i32,
    dpi: f32,
    app: &StudioAppState,
    hits: &mut Vec<HitTarget>,
) {
    let l = compute_home_layout(vw, vh, dpi);
    let s = |v: i32| scale_px(v, dpi);

    // Header
    fill_rect(hdc, l.header_bar, palette::BG_CHROME);
    draw_hline(hdc, 0, vw, l.header_bar.bottom() - 1, palette::BORDER_SUBTLE);
    let msz = s(16);
    draw_brand_mark(hdc, s(16), (l.header_bar.h - msz) / 2, msz);
    draw_text(
        hdc,
        Rect::new(s(42), 0, s(220), l.header_bar.h),
        "TailRemote Studio",
        fonts.subheading,
        palette::TEXT_PRIMARY,
        DT_LEFT,
    );
    let set_r = Rect::new(vw - s(98), (l.header_bar.h - s(26)) / 2, s(82), s(26));
    draw_button(
        hdc,
        hits,
        set_r,
        "Settings",
        fonts.body,
        palette::BG_CONTROL,
        palette::BORDER_SUBTLE,
        palette::TEXT_PRIMARY,
        UiAction::OpenSettingsWindow(SettingsTab::Audio),
    );

    // 1. Primary Actions: Host / Create Session + Join via Link/Code
    fill_rect(hdc, l.actions_box, palette::BG_SURFACE);
    draw_border(hdc, l.actions_box, palette::BORDER_SUBTLE);
    let ai = l.actions_box.inset(s(16));

    draw_text(hdc, Rect::new(ai.x, ai.y, ai.w, s(22)), "Start or Join a Session", fonts.subheading, palette::TEXT_PRIMARY, DT_LEFT);

    let row_y = ai.y + s(32);
    let row_h = s(34);
    let host_w = s(174);
    let host_r = Rect::new(ai.x, row_y, host_w, row_h);
    draw_button(
        hdc,
        hits,
        host_r,
        "Host / Create Session",
        fonts.body_bold,
        palette::ACCENT_TEAL_BG,
        if app.home_focus == HomeFocusTarget::HostButton { palette::FOCUS_RING } else { palette::ACCENT_CYAN },
        palette::TEXT_PRIMARY,
        UiAction::AttemptHostOffline,
    );

    let join_btn_w = s(96);
    let inp_x = host_r.right() + s(12);
    let inp_w = (ai.right() - inp_x - join_btn_w - s(8)).max(s(120));
    let inp_r = Rect::new(inp_x, row_y, inp_w, row_h);
    fill_rect(hdc, inp_r, palette::BG_INPUT);
    draw_border(
        hdc,
        inp_r,
        if app.focus_join_input { palette::FOCUS_RING } else { palette::BORDER_STRONG },
    );
    let inp_txt = if app.join_code_input.is_empty() {
        "Paste session link or invite code (transport offline)"
    } else {
        app.join_code_input.as_str()
    };
    draw_text(
        hdc,
        inp_r.inset(s(8)),
        inp_txt,
        fonts.body,
        if app.join_code_input.is_empty() { palette::TEXT_MUTED } else { palette::TEXT_PRIMARY },
        DT_LEFT,
    );
    hits.push(HitTarget { rect: inp_r, kind: HitKind::FocusJoinInput });

    let join_r = Rect::new(inp_r.right() + s(8), row_y, join_btn_w, row_h);
    draw_button(
        hdc,
        hits,
        join_r,
        "Join",
        fonts.body,
        palette::BG_CONTROL_DISABLED,
        palette::BORDER_SUBTLE,
        palette::TEXT_DISABLED,
        UiAction::AttemptJoinOffline,
    );

    draw_text(
        hdc,
        Rect::new(ai.x, row_y + row_h + s(10), ai.w, s(18)),
        &app.status_notice,
        fonts.caption,
        palette::TEXT_SECONDARY,
        DT_LEFT,
    );

    // 2. Empty Recent & Discovered Devices State (zero fake rooms/presets!)
    if l.recent_box.is_valid() {
        fill_rect(hdc, l.recent_box, palette::BG_SURFACE);
        draw_border(hdc, l.recent_box, palette::BORDER_SUBTLE);
        let ri = l.recent_box.inset(s(16));
        draw_text(hdc, Rect::new(ri.x, ri.y, ri.w, s(20)), "Recent Sessions & Discovered Devices", fonts.body_bold, palette::TEXT_SECONDARY, DT_LEFT);
        draw_hline(hdc, l.recent_box.x + 1, l.recent_box.right() - 1, ri.y + s(26), palette::BORDER_SUBTLE);

        let cy = ri.y + (ri.h / 2);
        draw_text(
            hdc,
            Rect::new(ri.x, cy - s(10), ri.w, s(20)),
            "No recent sessions or discovered devices.",
            fonts.body,
            palette::TEXT_SECONDARY,
            DT_CENTER,
        );
        draw_text(
            hdc,
            Rect::new(ri.x, cy + s(12), ri.w, s(18)),
            "Remote host discovery and live QUIC transport are not connected in this local shell build.",
            fonts.caption,
            palette::TEXT_MUTED,
            DT_CENTER,
        );
    }

    // 3. Separate Clearly Marked Local Demo Bar
    if l.local_demo_box.is_valid() {
        fill_rect(hdc, l.local_demo_box, palette::BG_ELEVATED);
        draw_border(hdc, l.local_demo_box, palette::DEMO_BORDER);
        let di = l.local_demo_box.inset(s(14));

        let pill_r = Rect::new(di.x, di.y, s(146), s(20));
        draw_pill(hdc, pill_r, "LOCAL DEMO · OFFLINE", fonts.caption, palette::DEMO_BG, palette::DEMO_BORDER, palette::DEMO_FG);
        let desc_w = (di.w - s(262)).max(s(140));
        draw_text_wrapped(
            hdc,
            Rect::new(di.x, di.y + s(24), desc_w, s(34)),
            "Synthetic H.264 D3D11 + WASAPI playback via C ABI DLL. No network or capture.",
            fonts.caption,
            palette::TEXT_SECONDARY,
            DT_LEFT,
        );

        let quick_r = Rect::new(di.right() - s(124), di.y + s(12), s(124), s(32));
        draw_button(
            hdc,
            hits,
            quick_r,
            "Start Local Demo",
            fonts.body_bold,
            palette::ACCENT_TEAL_BG,
            if app.home_focus == HomeFocusTarget::StartDemoButton { palette::FOCUS_RING } else { palette::ACCENT_CYAN },
            palette::TEXT_PRIMARY,
            UiAction::StartLocalDemo,
        );
        let pre_r = Rect::new(quick_r.x - s(122), di.y + s(12), s(114), s(32));
        draw_button(
            hdc,
            hits,
            pre_r,
            "Preflight Setup",
            fonts.body,
            palette::BG_CONTROL,
            if app.home_focus == HomeFocusTarget::PreflightButton { palette::FOCUS_RING } else { palette::BORDER_STRONG },
            palette::TEXT_PRIMARY,
            UiAction::OpenPreflight,
        );
    }
}

fn paint_preflight(
    hdc: HDC,
    fonts: &FontSet,
    vw: i32,
    vh: i32,
    dpi: f32,
    app: &StudioAppState,
    hits: &mut Vec<HitTarget>,
) {
    let l = compute_preflight_layout(vw, vh, dpi);
    let s = |v: i32| scale_px(v, dpi);

    // Header
    fill_rect(hdc, l.header_bar, palette::BG_CHROME);
    draw_hline(hdc, 0, vw, l.header_bar.bottom() - 1, palette::BORDER_SUBTLE);
    let back_r = Rect::new(s(14), (l.header_bar.h - s(26)) / 2, s(76), s(26));
    draw_button(hdc, hits, back_r, "← Home", fonts.body, palette::BG_CONTROL, palette::BORDER_SUBTLE, palette::TEXT_PRIMARY, UiAction::GoHome);
    draw_text(hdc, Rect::new(back_r.right() + s(12), 0, s(260), l.header_bar.h), "Session Preflight Setup", fonts.subheading, palette::TEXT_PRIMARY, DT_LEFT);

    // Centered Preflight Dialog Frame
    fill_rect(hdc, l.dialog_frame, palette::BG_SURFACE);
    draw_border(hdc, l.dialog_frame, palette::BORDER_STRONG);

    let bi = l.body_area.inset(s(20));
    let mut y = bi.y;
    let label_w = s(156);
    let row_h = s(34);
    let gap = s(10);

    draw_text(hdc, Rect::new(bi.x, y, bi.w - s(130), s(22)), "Configure Devices Before Entering Session", fonts.subheading, palette::TEXT_PRIMARY, DT_LEFT);
    draw_pill(hdc, Rect::new(bi.right() - s(128), y + s(1), s(128), s(20)), "NO DEVICE CAPTURE", fonts.caption, palette::DEMO_BG, palette::DEMO_BORDER, palette::DEMO_FG);
    y += s(34);

    // Row 1: Talkback Input
    draw_text(hdc, Rect::new(bi.x, y, label_w, row_h), "Talkback Input", fonts.body, palette::TEXT_SECONDARY, DT_LEFT);
    let val_x = bi.x + label_w;
    let val_w = (bi.right() - val_x).max(s(140));
    let tb_r = Rect::new(val_x, y, val_w, row_h);
    fill_rect(hdc, tb_r, palette::BG_INPUT);
    draw_border(hdc, tb_r, palette::BORDER_SUBTLE);
    draw_text(hdc, tb_r.inset(s(8)), "Off — microphone capture disabled in prototype", fonts.body, palette::TEXT_MUTED, DT_LEFT);
    y += row_h + gap;

    // Row 2: Speaker Output (honest WASAPI vs Null CI label!)
    draw_text(hdc, Rect::new(bi.x, y, label_w, row_h), "Speaker Output", fonts.body, palette::TEXT_SECONDARY, DT_LEFT);
    let out_r = Rect::new(val_x, y, val_w, row_h);
    fill_rect(hdc, out_r, palette::BG_ELEVATED);
    draw_border(hdc, out_r, palette::BORDER_STRONG);
    let out_lbl = app.settings.honest_output_label(&app.telemetry.audio_device_name);
    draw_text(hdc, out_r.inset(s(8)), &out_lbl, fonts.body, palette::TEXT_PRIMARY, DT_LEFT);
    y += row_h + gap;

    // Row 3: Camera
    draw_text(hdc, Rect::new(bi.x, y, label_w, row_h), "Camera", fonts.body, palette::TEXT_SECONDARY, DT_LEFT);
    let cam_r = Rect::new(val_x, y, val_w, row_h);
    fill_rect(hdc, cam_r, palette::BG_INPUT);
    draw_border(hdc, cam_r, palette::BORDER_SUBTLE);
    draw_text(hdc, cam_r.inset(s(8)), "Off — webcam capture disabled in prototype", fonts.body, palette::TEXT_MUTED, DT_LEFT);
    y += row_h + gap;

    // Row 4: Music / DAW Source (separate from Talkback!)
    draw_text(hdc, Rect::new(bi.x, y, label_w, row_h), "Music / DAW Source", fonts.body, palette::TEXT_SECONDARY, DT_LEFT);
    let daw_r = Rect::new(val_x, y, val_w, row_h);
    fill_rect(hdc, daw_r, palette::BG_ELEVATED);
    draw_border(hdc, daw_r, palette::ACCENT_TEAL_BORDER);
    draw_text(hdc, daw_r.inset(s(8)), "Local Synthetic PCM (FFI Demo — no capture)", fonts.body, palette::TEXT_PRIMARY, DT_LEFT);
    y += row_h + s(14);

    // Advanced section
    draw_hline(hdc, bi.x, bi.right(), y, palette::BORDER_SUBTLE);
    y += s(10);
    draw_text(hdc, Rect::new(bi.x, y, bi.w, s(18)), "ADVANCED AUDIO & DECODE (APPLIED TO LOCAL DEMO)", fonts.caption, palette::TEXT_MUTED, DT_LEFT);
    y += s(24);

    let bh = s(26);
    let mut x = bi.x;
    draw_text(hdc, Rect::new(x, y, s(44), bh), "Rate:", fonts.caption, palette::TEXT_SECONDARY, DT_LEFT);
    x += s(44);
    for &(rate, lbl) in &[(44100u32, "44.1 kHz"), (48000u32, "48 kHz")] {
        let on = app.settings.sample_rate == rate;
        let br = Rect::new(x, y, s(66), bh);
        draw_button(
            hdc,
            hits,
            br,
            lbl,
            fonts.mono,
            if on { palette::ACCENT_TEAL_BG } else { palette::BG_CONTROL },
            if on { palette::ACCENT_CYAN } else { palette::BORDER_SUBTLE },
            palette::TEXT_PRIMARY,
            UiAction::SetSampleRate(rate),
        );
        x = br.right() + s(6);
    }

    x += s(10);
    draw_text(hdc, Rect::new(x, y, s(44), bh), "Depth:", fonts.caption, palette::TEXT_SECONDARY, DT_LEFT);
    x += s(46);
    for &(bits, lbl) in &[(16u16, "16-bit"), (24u16, "24-bit")] {
        let on = app.settings.bit_depth == bits;
        let br = Rect::new(x, y, s(56), bh);
        draw_button(
            hdc,
            hits,
            br,
            lbl,
            fonts.mono,
            if on { palette::ACCENT_TEAL_BG } else { palette::BG_CONTROL },
            if on { palette::ACCENT_CYAN } else { palette::BORDER_SUBTLE },
            palette::TEXT_PRIMARY,
            UiAction::SetBitDepth(bits),
        );
        x = br.right() + s(6);
    }

    y += bh + s(10);
    let dec_r = Rect::new(bi.x, y, s(190), bh);
    draw_button(
        hdc,
        hits,
        dec_r,
        if app.settings.force_sw_decode { "Decode: Force CPU SW" } else { "Decode: Auto D3D11 HW" },
        fonts.caption,
        palette::BG_CONTROL,
        palette::BORDER_STRONG,
        palette::ACCENT_CYAN,
        UiAction::ToggleForceSwDecode,
    );
    let more_r = Rect::new(dec_r.right() + s(8), y, s(140), bh);
    draw_button(
        hdc,
        hits,
        more_r,
        "Full Settings…",
        fonts.caption,
        palette::BG_CONTROL,
        palette::BORDER_SUBTLE,
        palette::TEXT_PRIMARY,
        UiAction::OpenSettingsWindow(SettingsTab::Audio),
    );

    // Footer bar
    fill_rect(hdc, l.footer_area, palette::BG_CHROME);
    draw_hline(hdc, l.footer_area.x, l.footer_area.right(), l.footer_area.y, palette::BORDER_SUBTLE);
    let fy = l.footer_area.y + (l.footer_area.h - s(32)) / 2;
    let start_r = Rect::new(l.footer_area.right() - s(166), fy, s(150), s(32));
    draw_button(
        hdc,
        hits,
        start_r,
        "Start Local Demo",
        fonts.body_bold,
        palette::ACCENT_TEAL_BG,
        palette::ACCENT_CYAN,
        palette::TEXT_PRIMARY,
        UiAction::StartLocalDemo,
    );
    let cancel_r = Rect::new(start_r.x - s(92), fy, s(84), s(32));
    draw_button(
        hdc,
        hits,
        cancel_r,
        "Cancel",
        fonts.body,
        palette::BG_CONTROL,
        palette::BORDER_SUBTLE,
        palette::TEXT_PRIMARY,
        UiAction::GoHome,
    );
    draw_text_wrapped(
        hdc,
        Rect::new(l.footer_area.x + s(16), l.footer_area.y + s(10), (cancel_r.x - l.footer_area.x - s(24)).max(s(80)), s(34)),
        "Local synthetic demo only — no network ports or devices captured.",
        fonts.caption,
        palette::TEXT_MUTED,
        DT_LEFT,
    );
}

fn paint_session(
    hdc: HDC,
    fonts: &FontSet,
    vw: i32,
    vh: i32,
    dpi: f32,
    app: &StudioAppState,
    video_child_visible: bool,
    video_track_stopped: bool,
    hits: &mut Vec<HitTarget>,
) {
    let l = compute_session_layout(vw, vh, dpi, app.sidebar_open, app.fullscreen);
    let s = |v: i32| scale_px(v, dpi);

    // 1. Short Top Status HUD (honest FFI metrics only — ZERO fake RTT/live/connected!)
    fill_rect(hdc, l.status_hud, palette::BG_CHROME);
    draw_hline(hdc, 0, vw, l.status_hud.bottom() - 1, palette::BORDER_SUBTLE);

    let pill_h = (l.status_hud.h - s(10)).max(s(18));
    let pill_y = (l.status_hud.h - pill_h) / 2;
    let badge_r = Rect::new(s(8), pill_y, s(if app.loopback_demo { 134 } else { 96 }), pill_h);
    draw_pill(
        hdc,
        badge_r,
        if app.loopback_demo { "QUIC LOOPBACK" } else if app.telemetry.running { "LOCAL DEMO" } else { "IDLE · OFFLINE" },
        fonts.caption,
        if app.telemetry.running { palette::ACCENT_TEAL_BG } else { palette::DEMO_BG },
        if app.telemetry.running { palette::ACCENT_TEAL_BORDER } else { palette::DEMO_BORDER },
        if app.telemetry.running { palette::ACCENT_CYAN } else { palette::DEMO_FG },
    );

    // Right-side sidebar toggles (Stats / Participants / Audio / Chat) + Fullscreen
    let mut rx = vw - s(8);
    let fs_r = Rect::new(rx - s(46), pill_y, s(46), pill_h);
    draw_button(
        hdc,
        hits,
        fs_r,
        if app.fullscreen { "Exit" } else { "Full" },
        fonts.caption,
        if app.fullscreen { palette::ACCENT_TEAL_BG } else { palette::BG_CONTROL },
        if app.fullscreen { palette::ACCENT_CYAN } else { palette::BORDER_SUBTLE },
        palette::TEXT_PRIMARY,
        UiAction::ToggleFullscreen,
    );
    rx = fs_r.x - s(6);

    for &(tab, lbl, w) in &[
        (SidebarTab::Chat, "Chat", 48),
        (SidebarTab::Audio, "Audio", 54),
        (SidebarTab::Participants, "Participants", 82),
    ] {
        let active = app.sidebar_open && app.sidebar_tab == tab;
        let br = Rect::new(rx - s(w), pill_y, s(w), pill_h);
        draw_button(
            hdc,
            hits,
            br,
            lbl,
            fonts.caption,
            if active { palette::ACCENT_TEAL_BG } else { palette::BG_CONTROL },
            if active { palette::ACCENT_CYAN } else { palette::BORDER_SUBTLE },
            palette::TEXT_PRIMARY,
            UiAction::ToggleSidebarTab(tab),
        );
        rx = br.x - s(4);
    }

    let stats_r = Rect::new(rx - s(52), pill_y, s(52), pill_h);
    draw_button(
        hdc,
        hits,
        stats_r,
        "Stats",
        fonts.caption,
        if app.diagnostics_visible { palette::ACCENT_TEAL_BG } else { palette::BG_CONTROL },
        if app.diagnostics_visible { palette::ACCENT_CYAN } else { palette::BORDER_SUBTLE },
        palette::TEXT_PRIMARY,
        UiAction::ToggleDiagnosticsHud,
    );
    rx = stats_r.x - s(8);

    // Center HUD: clean minimal format by default; detailed FFI diagnostics only when Stats/Ctrl+D is toggled ON
    let hud_x = badge_r.right() + s(10);
    let hud_w = (rx - hud_x - s(6)).max(0);
    if hud_w > s(120) {
        let out_tag = if app.settings.use_null_audio_ci { "Null CI" } else { "WASAPI" };
        let hud_txt = if app.loopback_demo { format!("{} · {:.0} FPS · Null CI", app.loopback_status, app.telemetry.achieved_fps) } else if !app.telemetry.running {
            format!("Offline · {} ({})", app.settings.requested_format_short(), out_tag)
        } else if app.diagnostics_visible {
            format!(
                "{:.1} FPS · {} · dec {:.2}ms ren {:.2}ms · {} ({}) · UR {} · CPU {:.0}% · {:.0}MB",
                app.telemetry.achieved_fps,
                app.telemetry.active_decode_path,
                app.telemetry.decode_p50_ms,
                app.telemetry.render_p50_ms,
                app.settings.requested_format_short(),
                out_tag,
                app.telemetry.steady_underruns,
                app.telemetry.cpu_percent,
                app.telemetry.working_set_mb
            )
        } else {
            format!(
                "{:.0} FPS · {} · {} ({})",
                app.telemetry.achieved_fps,
                app.telemetry.active_decode_path,
                app.settings.requested_format_short(),
                out_tag
            )
        };
        draw_text(hdc, Rect::new(hud_x, 0, hud_w, l.status_hud.h), &hud_txt, fonts.mono, palette::TEXT_SECONDARY, DT_LEFT);
    }

    // 2. Central Video Stage (maximum area; child HWND paints live video when running)
    if l.video_stage.is_valid() && !video_child_visible {
        fill_rect(hdc, l.video_stage, palette::BG_STAGE_IDLE);
        let cy = l.video_stage.y + l.video_stage.h / 2;
        draw_text(
            hdc,
            Rect::new(l.video_stage.x + s(20), cy - s(16), l.video_stage.w - s(40), s(24)),
            if video_track_stopped { "Source ended" } else { "Remote Screen Area (Embedded Native Child HWND)" },
            fonts.subheading,
            palette::TEXT_SECONDARY,
            DT_CENTER,
        );
        if !app.telemetry.last_error.is_empty() {
            draw_text(
                hdc,
                Rect::new(l.video_stage.x + s(20), cy + s(12), l.video_stage.w - s(40), s(20)),
                &app.telemetry.last_error,
                fonts.mono,
                palette::DANGER_FG,
                DT_CENTER,
            );
        }
    }

    // 3. Optional Collapsible Right Sidebar (closed by default!)
    if l.sidebar_visible && l.right_sidebar.is_valid() {
        paint_session_sidebar(hdc, fonts, l.right_sidebar, dpi, app, hits);
    }

    // 4. Compact Bottom Control Toolbar (NOT a mixer!)
    if l.control_toolbar.is_valid() {
        paint_session_toolbar(hdc, fonts, l.control_toolbar, dpi, app, hits);
    }
}

fn paint_session_toolbar(
    hdc: HDC,
    fonts: &FontSet,
    r: Rect,
    dpi: f32,
    app: &StudioAppState,
    hits: &mut Vec<HitTarget>,
) {
    let s = |v: i32| scale_px(v, dpi);
    fill_rect(hdc, r, palette::BG_CHROME);
    draw_hline(hdc, r.x, r.right(), r.y, palette::BORDER_SUBTLE);

    let items: [(ToolbarIcon, &str, bool, bool, bool, UiAction); 7] = [
        (ToolbarIcon::Share, "Share", false, true, false, UiAction::DisabledFeatureNotice("Screen Share")),
        (ToolbarIcon::Mic, if app.talkback_muted() { "Mic Off" } else { "Mic Demo" }, !app.talkback_muted(), true, false, UiAction::ToggleSourceMute(1)),
        (ToolbarIcon::Camera, "Camera", false, true, false, UiAction::DisabledFeatureNotice("Camera")),
        (ToolbarIcon::Mixer, "Mixer", (app.sidebar_open && app.sidebar_tab == SidebarTab::Audio) || app.floating_mixer_open, false, false, UiAction::ToggleSidebarTab(SidebarTab::Audio)),
        (ToolbarIcon::Invite, "Invite", app.invite_open, false, false, UiAction::OpenInviteWindow),
        (ToolbarIcon::Settings, "Settings", app.settings_open, false, false, UiAction::OpenSettingsWindow(SettingsTab::Audio)),
        (ToolbarIcon::End, "End", false, false, true, UiAction::EndSession),
    ];

    let btn_w = s(76).min((r.w - s(48)) / 7);
    let gap = s(8);
    let total_w = btn_w * 7 + gap * 6;
    let start_x = ((r.w - total_w) / 2).max(s(8));
    let btn_h = (r.h - s(10)).max(s(32));
    let btn_y = r.y + (r.h - btn_h) / 2;

    for (i, &(icon, label, active, disabled_demo, is_danger, action)) in items.iter().enumerate() {
        let bx = start_x + (i as i32) * (btn_w + gap);
        let br = Rect::new(bx, btn_y, btn_w, btn_h);
        let (bg, border, fg) = if is_danger {
            (palette::DANGER_BG, palette::DANGER_BORDER, palette::DANGER_FG)
        } else if active {
            (palette::ACCENT_TEAL_BG, palette::ACCENT_CYAN, palette::TEXT_PRIMARY)
        } else if disabled_demo {
            (palette::BG_CONTROL_DISABLED, palette::BORDER_SUBTLE, palette::TEXT_MUTED)
        } else {
            (palette::BG_CONTROL, palette::BORDER_STRONG, palette::TEXT_PRIMARY)
        };

        fill_rect(hdc, br, bg);
        draw_border(hdc, br, border);
        draw_toolbar_icon(hdc, br.x + br.w / 2, br.y + s(13), s(12), icon, fg);
        draw_text(hdc, Rect::new(br.x + 2, br.bottom() - s(15), br.w - 4, s(14)), label, fonts.caption, fg, DT_CENTER);
        hits.push(HitTarget { rect: br, kind: HitKind::Action(action) });
    }
}

fn paint_session_sidebar(
    hdc: HDC,
    fonts: &FontSet,
    r: Rect,
    dpi: f32,
    app: &StudioAppState,
    hits: &mut Vec<HitTarget>,
) {
    let s = |v: i32| scale_px(v, dpi);
    fill_rect(hdc, r, palette::BG_SURFACE);
    draw_vline(hdc, r.x, r.y, r.bottom(), palette::BORDER_SUBTLE);

    let hdr_h = s(36);
    let hdr_r = Rect::new(r.x + 1, r.y, r.w - 1, hdr_h);
    fill_rect(hdc, hdr_r, palette::BG_CHROME);
    draw_hline(hdc, r.x, r.right(), hdr_r.bottom() - 1, palette::BORDER_SUBTLE);

    let title = match app.sidebar_tab {
        SidebarTab::Participants => "Participants",
        SidebarTab::Audio => "Audio Mixer",
        SidebarTab::Chat => "Chat",
    };
    draw_text(hdc, Rect::new(hdr_r.x + s(12), hdr_r.y, s(130), hdr_r.h), title, fonts.body_bold, palette::TEXT_PRIMARY, DT_LEFT);

    let close_r = Rect::new(hdr_r.right() - s(30), hdr_r.y + s(7), s(22), s(22));
    draw_button(hdc, hits, close_r, "×", fonts.body, palette::BG_CONTROL, palette::BORDER_SUBTLE, palette::TEXT_SECONDARY, UiAction::CloseSidebar);

    if app.sidebar_tab == SidebarTab::Audio {
        let pop_r = Rect::new(close_r.x - s(66), hdr_r.y + s(7), s(60), s(22));
        draw_button(hdc, hits, pop_r, "Pop out", fonts.caption, palette::BG_CONTROL, palette::BORDER_STRONG, palette::ACCENT_CYAN, UiAction::ToggleFloatingMixer);
    }

    let body = Rect::new(r.x + s(12), hdr_r.bottom() + s(10), r.w - s(24), (r.h - hdr_h - s(20)).max(0));
    match app.sidebar_tab {
        SidebarTab::Audio => paint_mixer_contents(hdc, fonts, body, dpi, app, hits),
        SidebarTab::Participants => {
            let mut y = body.y;
            let row = Rect::new(body.x, y, body.w, s(32));
            fill_rect(hdc, row, palette::BG_ELEVATED);
            draw_border(hdc, row, palette::BORDER_SUBTLE);
            draw_text(hdc, Rect::new(row.x + s(8), row.y, row.w / 2 + s(20), row.h), "You (Local Demo)", fonts.body_bold, palette::TEXT_PRIMARY, DT_LEFT);
            draw_text(hdc, Rect::new(row.x + row.w / 2, row.y, row.w / 2 - s(8), row.h), "Local", fonts.caption, palette::ACCENT_CYAN, DT_RIGHT);
            y = row.bottom() + s(14);

            draw_text(hdc, Rect::new(body.x, y, body.w, s(18)), "No remote participants connected.", fonts.body, palette::TEXT_SECONDARY, DT_LEFT);
            y += s(20);
            draw_text(hdc, Rect::new(body.x, y, body.w, s(16)), "Network transport is offline in this shell.", fonts.caption, palette::TEXT_MUTED, DT_LEFT);
            y += s(28);

            let inv_r = Rect::new(body.x, y, body.w, s(28));
            draw_button(hdc, hits, inv_r, "Invite Preview…", fonts.body, palette::BG_CONTROL, palette::BORDER_STRONG, palette::TEXT_PRIMARY, UiAction::OpenInviteWindow);
        }
        SidebarTab::Chat => {
            draw_text(hdc, Rect::new(body.x, body.y, body.w, s(20)), "Chat Unavailable (Offline)", fonts.body_bold, palette::TEXT_SECONDARY, DT_LEFT);
            draw_text(hdc, Rect::new(body.x, body.y + s(24), body.w, s(18)), "Messaging is disabled until transport is wired.", fonts.caption, palette::TEXT_MUTED, DT_LEFT);
        }
    }
}

fn paint_mixer_contents(
    hdc: HDC,
    fonts: &FontSet,
    body: Rect,
    dpi: f32,
    app: &StudioAppState,
    hits: &mut Vec<HitTarget>,
) {
    let s = |v: i32| scale_px(v, dpi);
    let mut y = body.y;

    // Participant group header (only "You (Local Demo)" — zero fake participants!)
    draw_text(hdc, Rect::new(body.x, y, body.w, s(16)), "YOU (LOCAL DEMO)", fonts.caption, palette::TEXT_MUTED, DT_LEFT);
    y += s(20);

    let row_h = s(78);
    let gap = s(8);
    for src in &app.audio_sources {
        if y + row_h > body.bottom() - s(38) {
            break;
        }
        let rr = Rect::new(body.x, y, body.w, row_h);
        fill_rect(hdc, rr, palette::BG_ELEVATED);
        draw_border(hdc, rr, if src.is_live_ffi { palette::BORDER_STRONG } else { palette::BORDER_SUBTLE });
        let ri = rr.inset(s(7));

        // Top row: Source name + LIVE/DEMO badge + Gear button
        let gear_r = Rect::new(ri.right() - s(22), ri.y, s(22), s(18));
        draw_button(hdc, hits, gear_r, "⚙", fonts.caption, palette::BG_CONTROL, palette::BORDER_SUBTLE, palette::TEXT_SECONDARY, UiAction::OpenSourceSettings(src.id));

        let tag_r = Rect::new(gear_r.x - s(46), ri.y, s(42), s(18));
        if src.is_live_ffi {
            draw_pill(hdc, tag_r, "LIVE", fonts.caption, palette::ACCENT_TEAL_BG, palette::ACCENT_TEAL_BORDER, palette::ACCENT_CYAN);
        } else {
            draw_pill(hdc, tag_r, "DEMO", fonts.caption, palette::DEMO_BG, palette::DEMO_BORDER, palette::DEMO_FG);
        }

        draw_text(hdc, Rect::new(ri.x, ri.y, (tag_r.x - ri.x - s(4)).max(s(40)), s(18)), &src.label, fonts.body_bold, palette::TEXT_PRIMARY, DT_LEFT);
        draw_text(hdc, Rect::new(ri.x, ri.y + s(18), ri.w, s(14)), &src.detail, fonts.caption, palette::TEXT_MUTED, DT_LEFT);

        // Stereo dBFS meter
        let mr = Rect::new(ri.x, ri.y + s(34), ri.w, s(10));
        paint_stereo_meter(hdc, mr, src.meter.norm_l(), src.meter.norm_r());

        // Bottom row: Mute, Solo, compact Gain slider, dB value
        let cy = ri.y + s(48);
        let m_r = Rect::new(ri.x, cy, s(24), s(18));
        draw_button(
            hdc,
            hits,
            m_r,
            "M",
            fonts.caption,
            if src.muted { palette::DANGER_BG } else { palette::BG_CONTROL },
            if src.muted { palette::DANGER_BORDER } else { palette::BORDER_SUBTLE },
            if src.muted { palette::DANGER_FG } else { palette::TEXT_PRIMARY },
            UiAction::ToggleSourceMute(src.id),
        );
        let s_r = Rect::new(m_r.right() + s(4), cy, s(24), s(18));
        draw_button(
            hdc,
            hits,
            s_r,
            "S",
            fonts.caption,
            if src.solo { palette::SOLO_BG } else { palette::BG_CONTROL },
            if src.solo { palette::SOLO_BORDER } else { palette::BORDER_SUBTLE },
            if src.solo { palette::SOLO_FG } else { palette::TEXT_PRIMARY },
            UiAction::ToggleSourceSolo(src.id),
        );

        let db_w = s(44);
        let track_x = s_r.right() + s(6);
        let track_w = (ri.right() - track_x - db_w - s(4)).max(s(36));
        let track_r = Rect::new(track_x, cy + s(2), track_w, s(14));
        fill_rect(hdc, track_r, palette::METER_BG);
        draw_border(hdc, track_r, palette::BORDER_SUBTLE);
        let norm_g = ((src.gain_db + 60.0) / 66.0).clamp(0.0, 1.0);
        let fw = ((track_r.w - 2) as f32 * norm_g).round() as i32;
        if fw > 0 {
            fill_rect(hdc, Rect::new(track_r.x + 1, track_r.y + 1, fw, track_r.h - 2), if src.muted { palette::BORDER_STRONG } else { palette::ACCENT_TEAL_BORDER });
        }
        let thumb_x = (track_r.x + fw).clamp(track_r.x + 1, track_r.right() - s(3));
        fill_rect(hdc, Rect::new(thumb_x, track_r.y, s(3), track_r.h), palette::ACCENT_CYAN);
        hits.push(HitTarget { rect: track_r, kind: HitKind::SourceGainSlider { source_id: src.id, track_rect: track_r } });

        let db_lbl = if src.gain_db <= -59.5 { "-inf".to_string() } else { format!("{:+.0}dB", src.gain_db) };
        draw_text(hdc, Rect::new(track_r.right() + s(4), cy, db_w, s(18)), &db_lbl, fonts.mono, palette::TEXT_SECONDARY, DT_RIGHT);

        y = rr.bottom() + gap;
    }

    // "+ Add audio source" button
    if y + s(28) <= body.bottom() {
        let add_r = Rect::new(body.x, y, body.w, s(28));
        draw_button(
            hdc,
            hits,
            add_r,
            "+ Add audio source (Demo)",
            fonts.caption,
            palette::BG_CONTROL,
            palette::BORDER_STRONG,
            palette::TEXT_PRIMARY,
            UiAction::AddDemoAudioSource,
        );
    }
}

fn paint_stereo_meter(hdc: HDC, r: Rect, norm_l: f32, norm_r: f32) {
    if !r.is_valid() {
        return;
    }
    fill_rect(hdc, r, palette::METER_BG);
    draw_border(hdc, r, palette::BORDER_SUBTLE);
    let inner = r.inset(1);
    if !inner.is_valid() {
        return;
    }
    let bh = ((inner.h - 1) / 2).max(2);
    paint_meter_bar(hdc, Rect::new(inner.x, inner.y, inner.w, bh), norm_l);
    paint_meter_bar(hdc, Rect::new(inner.x, inner.y + bh + 1, inner.w, bh), norm_r);
}

fn paint_meter_bar(hdc: HDC, r: Rect, norm: f32) {
    let tw = ((r.w as f32) * norm.clamp(0.0, 1.0)).round() as i32;
    if tw <= 0 {
        return;
    }
    let g_lim = ((r.w as f32) * 0.83).round() as i32;
    let a_lim = ((r.w as f32) * 0.96).round() as i32;
    let gw = tw.min(g_lim);
    if gw > 0 {
        fill_rect(hdc, Rect::new(r.x, r.y, gw, r.h), palette::METER_GREEN);
    }
    if tw > g_lim {
        let aw = (tw - g_lim).min(a_lim - g_lim);
        if aw > 0 {
            fill_rect(hdc, Rect::new(r.x + g_lim, r.y, aw, r.h), palette::METER_AMBER);
        }
    }
    if tw > a_lim {
        fill_rect(hdc, Rect::new(r.x + a_lim, r.y, tw - a_lim, r.h), palette::METER_RED);
    }
}

/// Separate compact Invite modal window (never overlaps child HWND z-order!).
pub fn paint_invite_window(target_hdc: HDC, w: i32, h: i32, dpi: f32, app: &StudioAppState) -> Vec<HitTarget> {
    run_double_buffered(target_hdc, w, h, dpi, |hdc, fonts, hits| {
        let s = |v: i32| scale_px(v, dpi);
        let pad = s(16);

        draw_text(hdc, Rect::new(pad, pad, w - s(168), s(24)), "Invite Collaborators", fonts.subheading, palette::TEXT_PRIMARY, DT_LEFT);
        draw_pill(hdc, Rect::new(w - pad - s(142), pad + s(2), s(142), s(20)), "OFFLINE DEMO PREVIEW", fonts.caption, palette::DEMO_BG, palette::DEMO_BORDER, palette::DEMO_FG);

        draw_text_wrapped(
            hdc,
            Rect::new(pad, pad + s(32), w - pad * 2, s(32)),
            "Network transport is offline. The preview string below is not a live session invite link.",
            fonts.caption,
            palette::TEXT_SECONDARY,
            DT_LEFT,
        );

        let link_y = pad + s(70);
        let copy_w = s(138);
        let link_r = Rect::new(pad, link_y, (w - pad * 2 - copy_w - s(8)).max(s(120)), s(32));
        fill_rect(hdc, link_r, palette::BG_INPUT);
        draw_border(hdc, link_r, palette::BORDER_STRONG);
        draw_text(hdc, link_r.inset(s(8)), "tailremote://demo-offline/preview-only", fonts.mono, palette::TEXT_MUTED, DT_LEFT);

        let copy_r = Rect::new(link_r.right() + s(8), link_y, copy_w, s(32));
        draw_button(
            hdc,
            hits,
            copy_r,
            if app.invite_copied_feedback { "Copied Preview" } else { "Copy Demo Preview" },
            fonts.caption,
            palette::ACCENT_TEAL_BG,
            palette::ACCENT_CYAN,
            palette::TEXT_PRIMARY,
            UiAction::CopyInviteDemoLink,
        );

        let wr_r = Rect::new(pad, link_y + s(44), w - pad * 2, s(28));
        fill_rect(hdc, wr_r, palette::BG_SURFACE);
        draw_border(hdc, wr_r, palette::BORDER_SUBTLE);
        draw_text(hdc, wr_r.inset(s(8)), "Waiting room approval — disabled (transport offline)", fonts.caption, palette::TEXT_MUTED, DT_LEFT);

        let close_r = Rect::new(w - pad - s(80), h - pad - s(30), s(80), s(30));
        draw_button(hdc, hits, close_r, "Close", fonts.body, palette::BG_CONTROL, palette::BORDER_STRONG, palette::TEXT_PRIMARY, UiAction::CloseInviteWindow);
    })
}

/// Separate Settings window with Audio / Video / Network / Permissions tabs.
pub fn paint_settings_window(target_hdc: HDC, w: i32, h: i32, dpi: f32, app: &StudioAppState) -> Vec<HitTarget> {
    run_double_buffered(target_hdc, w, h, dpi, |hdc, fonts, hits| {
        let s = |v: i32| scale_px(v, dpi);
        let rail_w = s(144);
        let footer_h = s(48);

        // Left tab rail
        let rail_r = Rect::new(0, 0, rail_w, h - footer_h);
        fill_rect(hdc, rail_r, palette::BG_CHROME);
        draw_vline(hdc, rail_w - 1, 0, h - footer_h, palette::BORDER_SUBTLE);

        draw_text(hdc, Rect::new(s(14), s(14), rail_w - s(24), s(22)), "Settings", fonts.subheading, palette::TEXT_PRIMARY, DT_LEFT);
        let tabs = [
            (SettingsTab::Audio, "Audio"),
            (SettingsTab::Video, "Video"),
            (SettingsTab::Network, "Network"),
            (SettingsTab::Permissions, "Permissions"),
        ];
        for (i, &(tab, lbl)) in tabs.iter().enumerate() {
            let ty = s(48) + (i as i32) * s(34);
            let tr = Rect::new(s(10), ty, rail_w - s(20), s(28));
            let active = app.settings_tab == tab;
            draw_button(
                hdc,
                hits,
                tr,
                lbl,
                if active { fonts.body_bold } else { fonts.body },
                if active { palette::ACCENT_TEAL_BG } else { palette::BG_CHROME },
                if active { palette::ACCENT_CYAN } else { palette::BG_CHROME },
                if active { palette::TEXT_PRIMARY } else { palette::TEXT_SECONDARY },
                UiAction::SelectSettingsTab(tab),
            );
        }

        // Right content pane
        let content = Rect::new(rail_w + s(18), s(16), (w - rail_w - s(36)).max(s(120)), (h - footer_h - s(32)).max(s(100)));
        let mut y = content.y;
        let bh = s(26);

        match app.settings_tab {
            SettingsTab::Audio => {
                draw_text(hdc, Rect::new(content.x, y, content.w, s(22)), "Audio Settings", fonts.subheading, palette::TEXT_PRIMARY, DT_LEFT);
                y += s(30);

                // Output device + separate non-truncated Actual FFI & Mix lines
                let out_lbl = format!("Output: {}", app.settings.honest_output_label(&app.telemetry.audio_device_name));
                draw_text_wrapped(hdc, Rect::new(content.x, y, content.w, s(22)), &out_lbl, fonts.body, palette::TEXT_PRIMARY, DT_LEFT);
                y += s(24);
                let act_lbl = format!(
                    "Actual FFI: {}",
                    if app.telemetry.actual_audio_format.is_empty() { "Idle" } else { &app.telemetry.actual_audio_format }
                );
                draw_text_wrapped(hdc, Rect::new(content.x, y, content.w, s(20)), &act_lbl, fonts.mono, palette::TEXT_SECONDARY, DT_LEFT);
                y += s(20);
                let mix_lbl = format!(
                    "Mix Format: {}",
                    if app.telemetry.audio_mix_format.is_empty() { "n/a" } else { &app.telemetry.audio_mix_format }
                );
                draw_text_wrapped(hdc, Rect::new(content.x, y, content.w, s(20)), &mix_lbl, fonts.mono, palette::TEXT_MUTED, DT_LEFT);
                y += s(26);

                // Sample rate 44.1 / 48 kHz
                draw_text(hdc, Rect::new(content.x, y, s(100), bh), "Sample Rate", fonts.body, palette::TEXT_SECONDARY, DT_LEFT);
                let mut x = content.x + s(108);
                for &(rate, lbl) in &[(44100u32, "44.1 kHz"), (48000u32, "48 kHz")] {
                    let on = app.settings.sample_rate == rate;
                    let br = Rect::new(x, y, s(76), bh);
                    draw_button(hdc, hits, br, lbl, fonts.mono, if on { palette::ACCENT_TEAL_BG } else { palette::BG_CONTROL }, if on { palette::ACCENT_CYAN } else { palette::BORDER_SUBTLE }, palette::TEXT_PRIMARY, UiAction::SetSampleRate(rate));
                    x = br.right() + s(8);
                }
                y += bh + s(10);

                // Bit depth 16 / 24
                draw_text(hdc, Rect::new(content.x, y, s(100), bh), "Bit Depth", fonts.body, palette::TEXT_SECONDARY, DT_LEFT);
                x = content.x + s(108);
                for &(bits, lbl) in &[(16u16, "16-bit"), (24u16, "24-bit")] {
                    let on = app.settings.bit_depth == bits;
                    let br = Rect::new(x, y, s(76), bh);
                    draw_button(hdc, hits, br, lbl, fonts.mono, if on { palette::ACCENT_TEAL_BG } else { palette::BG_CONTROL }, if on { palette::ACCENT_CYAN } else { palette::BORDER_SUBTLE }, palette::TEXT_PRIMARY, UiAction::SetBitDepth(bits));
                    x = br.right() + s(8);
                }
                y += bh + s(10);

                // Transport codec mode: PCM / Opus / Hybrid
                draw_text(hdc, Rect::new(content.x, y, s(100), bh), "Audio Mode", fonts.body, palette::TEXT_SECONDARY, DT_LEFT);
                x = content.x + s(108);
                for &(mode, lbl) in &[(AudioCodecMode::Pcm, "PCM"), (AudioCodecMode::Opus, "Opus [Demo]"), (AudioCodecMode::Hybrid, "Hybrid [Demo]")] {
                    let on = app.settings.codec_mode == mode;
                    let bw = if mode == AudioCodecMode::Pcm { s(58) } else { s(88) };
                    let br = Rect::new(x, y, bw, bh);
                    draw_button(hdc, hits, br, lbl, fonts.caption, if on { palette::ACCENT_TEAL_BG } else { palette::BG_CONTROL }, if on { palette::ACCENT_CYAN } else { palette::BORDER_SUBTLE }, palette::TEXT_PRIMARY, UiAction::SetCodecMode(mode));
                    x = br.right() + s(6);
                }
                y += bh + s(18);

                // Advanced: Buffer size
                draw_hline(hdc, content.x, content.right(), y, palette::BORDER_SUBTLE);
                y += s(10);
                draw_text(hdc, Rect::new(content.x, y, content.w, s(18)), "ADVANCED BUFFER", fonts.caption, palette::TEXT_MUTED, DT_LEFT);
                y += s(24);
                draw_text(hdc, Rect::new(content.x, y, s(100), bh), "Buffer Target", fonts.body, palette::TEXT_SECONDARY, DT_LEFT);
                x = content.x + s(108);
                for &(ms, lbl) in &[(20u32, "20 ms"), (40u32, "40 ms"), (80u32, "80 ms"), (120u32, "120 ms")] {
                    let on = app.settings.buffer_ms == ms;
                    let br = Rect::new(x, y, s(58), bh);
                    draw_button(hdc, hits, br, lbl, fonts.mono, if on { palette::ACCENT_TEAL_BG } else { palette::BG_CONTROL }, if on { palette::ACCENT_CYAN } else { palette::BORDER_SUBTLE }, palette::TEXT_PRIMARY, UiAction::SetBufferMs(ms));
                    x = br.right() + s(6);
                }
            }
            SettingsTab::Video => {
                draw_text(hdc, Rect::new(content.x, y, content.w, s(22)), "Video Settings", fonts.subheading, palette::TEXT_PRIMARY, DT_LEFT);
                y += s(32);

                let gpu = if app.telemetry.gpu_adapter.is_empty() { "Detected on session start" } else { &app.telemetry.gpu_adapter };
                draw_text(hdc, Rect::new(content.x, y, content.w, s(20)), &format!("GPU Adapter: {gpu}"), fonts.body, palette::TEXT_PRIMARY, DT_LEFT);
                y += s(24);
                draw_text(hdc, Rect::new(content.x, y, content.w, s(20)), &format!("Active Decode Path: {}", if app.telemetry.active_decode_path.is_empty() { "Idle" } else { &app.telemetry.active_decode_path }), fonts.mono, palette::TEXT_SECONDARY, DT_LEFT);
                y += s(30);

                let dec_r = Rect::new(content.x, y, s(210), bh);
                draw_button(
                    hdc,
                    hits,
                    dec_r,
                    if app.settings.force_sw_decode { "Decoder: Force CPU Software" } else { "Decoder: Auto D3D11 Hardware" },
                    fonts.body,
                    palette::BG_CONTROL,
                    palette::BORDER_STRONG,
                    palette::ACCENT_CYAN,
                    UiAction::ToggleForceSwDecode,
                );
                y += bh + s(16);

                draw_text(hdc, Rect::new(content.x, y, s(120), bh), "Local Demo Res", fonts.body, palette::TEXT_SECONDARY, DT_LEFT);
                let mut x = content.x + s(124);
                for &(rw, rh, lbl) in &[(640u32, 368u32, "640x368"), (1280u32, 720u32, "1280x720")] {
                    let on = app.settings.demo_video_width == rw && app.settings.demo_video_height == rh;
                    let br = Rect::new(x, y, s(82), bh);
                    draw_button(hdc, hits, br, lbl, fonts.mono, if on { palette::ACCENT_TEAL_BG } else { palette::BG_CONTROL }, if on { palette::ACCENT_CYAN } else { palette::BORDER_SUBTLE }, palette::TEXT_PRIMARY, UiAction::SetDemoResolution(rw, rh));
                    x = br.right() + s(8);
                }
            }
            SettingsTab::Network => {
                draw_text(hdc, Rect::new(content.x, y, content.w, s(22)), "Network Transport", fonts.subheading, palette::TEXT_PRIMARY, DT_LEFT);
                y += s(32);
                draw_text_wrapped(hdc, Rect::new(content.x, y, content.w, s(36)), "Status: Offline — transport layer is not integrated in this UI shell.", fonts.body, palette::DEMO_FG, DT_LEFT);
                y += s(38);
                draw_text_wrapped(hdc, Rect::new(content.x, y, content.w, s(22)), "Open sockets / listening ports: None (0).", fonts.mono, palette::TEXT_SECONDARY, DT_LEFT);
                y += s(26);
                draw_text_wrapped(hdc, Rect::new(content.x, y, content.w, s(34)), "QUIC / Hybrid PCM+FEC+Opus transport is developed independently via the MediaSink / SessionSource boundary.", fonts.caption, palette::TEXT_MUTED, DT_LEFT);
            }
            SettingsTab::Permissions => {
                draw_text(hdc, Rect::new(content.x, y, content.w, s(22)), "Local Device Permissions & Privacy", fonts.subheading, palette::TEXT_PRIMARY, DT_LEFT);
                y += s(32);
                for line in &[
                    "Microphone capture: Disabled (not requested)",
                    "Camera capture: Disabled (not requested)",
                    "Screen capture: Disabled (not requested)",
                    "Remote input injection: Disabled (not implemented)",
                    "Network ports / discovery: Disabled (offline prototype)",
                ] {
                    draw_text_wrapped(hdc, Rect::new(content.x, y, content.w, s(24)), line, fonts.body, palette::TEXT_SECONDARY, DT_LEFT);
                    y += s(28);
                }
            }
        }

        // Footer bar
        let foot_r = Rect::new(0, h - footer_h, w, footer_h);
        fill_rect(hdc, foot_r, palette::BG_CHROME);
        draw_hline(hdc, 0, w, foot_r.y, palette::BORDER_SUBTLE);
        let fy = foot_r.y + (footer_h - s(28)) / 2;

        let close_r = Rect::new(w - s(92), fy, s(78), s(28));
        draw_button(hdc, hits, close_r, "Close", fonts.body, palette::BG_CONTROL, palette::BORDER_SUBTLE, palette::TEXT_PRIMARY, UiAction::CloseSettingsWindow);
        let apply_r = Rect::new(close_r.x - s(148), fy, s(140), s(28));
        draw_button(
            hdc,
            hits,
            apply_r,
            if app.settings_dirty_restart { "Apply & Restart" } else { "Apply" },
            fonts.body_bold,
            palette::ACCENT_TEAL_BG,
            palette::ACCENT_CYAN,
            palette::TEXT_PRIMARY,
            UiAction::ApplySettings,
        );
    })
}

/// Separate floating / pinned Win32 Mixer tool window (zero overlap over child HWND!).
pub fn paint_floating_mixer_window(target_hdc: HDC, w: i32, h: i32, dpi: f32, app: &StudioAppState) -> Vec<HitTarget> {
    run_double_buffered(target_hdc, w, h, dpi, |hdc, fonts, hits| {
        let s = |v: i32| scale_px(v, dpi);
        let hdr_h = s(36);
        let hdr_r = Rect::new(0, 0, w, hdr_h);
        fill_rect(hdc, hdr_r, palette::BG_CHROME);
        draw_hline(hdc, 0, w, hdr_h - 1, palette::BORDER_SUBTLE);

        draw_text(hdc, Rect::new(s(12), 0, s(130), hdr_h), "Studio Mixer", fonts.body_bold, palette::TEXT_PRIMARY, DT_LEFT);

        let dock_r = Rect::new(w - s(62), s(7), s(52), s(22));
        draw_button(hdc, hits, dock_r, "Dock", fonts.caption, palette::BG_CONTROL, palette::BORDER_SUBTLE, palette::TEXT_PRIMARY, UiAction::ToggleSidebarTab(SidebarTab::Audio));

        let pin_r = Rect::new(dock_r.x - s(82), s(7), s(76), s(22));
        draw_button(
            hdc,
            hits,
            pin_r,
            if app.floating_mixer_pinned { "Pinned ✓" } else { "Pin Top" },
            fonts.caption,
            if app.floating_mixer_pinned { palette::ACCENT_TEAL_BG } else { palette::BG_CONTROL },
            if app.floating_mixer_pinned { palette::ACCENT_CYAN } else { palette::BORDER_SUBTLE },
            palette::TEXT_PRIMARY,
            UiAction::ToggleFloatingMixerPin,
        );

        let body = Rect::new(s(12), hdr_h + s(10), (w - s(24)).max(s(80)), (h - hdr_h - s(20)).max(s(80)));
        paint_mixer_contents(hdc, fonts, body, dpi, app, hits);
    })
}

#[derive(Clone, Copy, Debug)]
pub struct CaptureSummary {
    pub width: u32,
    pub height: u32,
    pub non_black_ratio: f64,
    pub distinct_luma_buckets: u32,
}

fn analyze_bgr24(pixels: &[u8], w: usize, h: usize, row_stride: usize) -> (f64, u32) {
    let mut non_black = 0u64;
    let mut total = 0u64;
    let mut buckets = [false; 32];
    for y in (0..h).step_by(2) {
        let row = &pixels[y * row_stride..];
        for x in (0..w).step_by(2) {
            let b = row[x * 3] as u32;
            let g = row[x * 3 + 1] as u32;
            let r = row[x * 3 + 2] as u32;
            let luma = (r * 77 + g * 150 + b * 29) >> 8;
            if r > 4 || g > 4 || b > 4 {
                non_black += 1;
            }
            buckets[(luma >> 3).min(31) as usize] = true;
            total += 1;
        }
    }
    let ratio = if total > 0 { non_black as f64 / total as f64 } else { 0.0 };
    let distinct = buckets.iter().filter(|&&v| v).count() as u32;
    (ratio, distinct)
}

/// Captures the exact CLIENT area of any Win32 window without non-client clipping,
/// retries via `PW_CLIENTONLY` (`WM_PRINTCLIENT`) if DWM composition returned blank,
/// and enforces non-blank meaningful variation before writing the BMP.
pub fn capture_window_bmp(hwnd: HWND, path: &str) -> Result<CaptureSummary, String> {
    capture_window_bmp_impl(hwnd,path,false)
}
/// Only for the explicit isolated loopback CI mode: verify the D3D-rendered
/// synthetic color stage, not merely the GDI chrome. Some PrintWindow paths
/// omit the swap chain, so fall back to the visible window's exact client
/// rectangle on the CI desktop. Never used in the ordinary local demo.
pub fn capture_loopback_window_bmp(hwnd: HWND,path:&str)->Result<CaptureSummary,String>{
    capture_window_bmp_impl(hwnd,path,true)
}
fn stage_chroma(px:&[u8],w:usize,h:usize,stride:usize)->f64{
    let mut total=0usize;let mut chroma=0usize;
    for y in (h/8..7*h/8).step_by(8){let row=&px[y*stride..];
        for x in (w/6..5*w/6).step_by(8){
            let v=[row[3*x],row[3*x+1],row[3*x+2]];total+=1;
            if v.iter().max().unwrap()-v.iter().min().unwrap()>25{chroma+=1;}
        }
    }
    chroma as f64/total.max(1) as f64
}
fn capture_window_bmp_impl(hwnd: HWND, path: &str, stage:bool) -> Result<CaptureSummary, String> {
    if hwnd.is_null() {
        return Err("NULL hwnd".to_string());
    }
    unsafe {
        // Ensure any pending paint is flushed before capture.
        InvalidateRect(hwnd, std::ptr::null(), 0);
        UpdateWindow(hwnd);

        let mut win_rc = RECT::default();
        let mut cli_rc = RECT::default();
        if GetWindowRect(hwnd, &mut win_rc) == 0 || GetClientRect(hwnd, &mut cli_rc) == 0 {
            return Err("GetWindowRect/GetClientRect failed".to_string());
        }
        let win_w = (win_rc.right - win_rc.left).max(1);
        let win_h = (win_rc.bottom - win_rc.top).max(1);
        let cli_w = (cli_rc.right - cli_rc.left).max(1);
        let cli_h = (cli_rc.bottom - cli_rc.top).max(1);

        let mut origin = POINT { x: 0, y: 0 };
        ClientToScreen(hwnd, &mut origin);
        let off_x = (origin.x - win_rc.left).clamp(0, (win_w - cli_w).max(0));
        let off_y = (origin.y - win_rc.top).clamp(0, (win_h - cli_h).max(0));

        let wnd_dc = GetDC(hwnd);
        if wnd_dc.is_null() {
            return Err("GetDC failed".to_string());
        }

        let full_dc = CreateCompatibleDC(wnd_dc);
        let full_bmp = CreateCompatibleBitmap(wnd_dc, win_w, win_h);
        let old_full = SelectObject(full_dc, full_bmp);

        let crop_dc = CreateCompatibleDC(wnd_dc);
        let crop_bmp = CreateCompatibleBitmap(wnd_dc, cli_w, cli_h);
        let old_crop = SelectObject(crop_dc, crop_bmp);

        let row_stride = ((cli_w * 3 + 3) & !3) as usize;
        let pixel_bytes = row_stride * (cli_h as usize);
        let mut pixels = vec![0u8; pixel_bytes];

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: cli_w,
                biHeight: cli_h,
                biPlanes: 1,
                biBitCount: 24,
                biCompression: BI_RGB,
                biSizeImage: pixel_bytes as u32,
                ..Default::default()
            },
            bmiColors: [0],
        };

        // Pass 1: PrintWindow(PW_RENDERFULLCONTENT) -> crop exact client area.
        let ok1 = PrintWindow(hwnd, full_dc, PW_RENDERFULLCONTENT);
        if ok1 != 0 {
            BitBlt(crop_dc, 0, 0, cli_w, cli_h, full_dc, off_x, off_y, SRCCOPY);
        }
        let mut lines = if ok1 != 0 {
            GetDIBits(crop_dc, crop_bmp, 0, cli_h as u32, pixels.as_mut_ptr() as *mut _, &mut bmi, DIB_RGB_COLORS)
        } else {
            0
        };
        let (mut non_black, mut distinct) = if lines > 0 {
            analyze_bgr24(&pixels, cli_w as usize, cli_h as usize, row_stride)
        } else {
            (0.0, 0)
        };

        // Pass 2 fallback: PrintWindow(PW_CLIENTONLY) directly triggers WM_PRINTCLIENT into crop_dc.
        if non_black < 0.05 || distinct < 4 {
            let ok2 = PrintWindow(hwnd, crop_dc, PW_CLIENTONLY);
            if ok2 != 0 {
                lines = GetDIBits(crop_dc, crop_bmp, 0, cli_h as u32, pixels.as_mut_ptr() as *mut _, &mut bmi, DIB_RGB_COLORS);
                if lines > 0 {
                    let (nb2, d2) = analyze_bgr24(&pixels, cli_w as usize, cli_h as usize, row_stride);
                    non_black = nb2;
                    distinct = d2;
                }
            }
        }

        if stage && (lines==0||stage_chroma(&pixels,cli_w as usize,cli_h as usize,row_stride)<0.10){
            let screen_dc=GetDC(std::ptr::null_mut());
            if !screen_dc.is_null(){
                if BitBlt(crop_dc,0,0,cli_w,cli_h,screen_dc,origin.x,origin.y,SRCCOPY|0x40000000)!=0{
                    let n=GetDIBits(crop_dc,crop_bmp,0,cli_h as u32,pixels.as_mut_ptr() as *mut _,&mut bmi,DIB_RGB_COLORS);
                    if n>0{lines=n;(non_black,distinct)=analyze_bgr24(&pixels,cli_w as usize,cli_h as usize,row_stride);}
                }
                ReleaseDC(std::ptr::null_mut(),screen_dc);
            }
        }
        SelectObject(crop_dc, old_crop);
        DeleteObject(crop_bmp);
        DeleteDC(crop_dc);
        SelectObject(full_dc, old_full);
        DeleteObject(full_bmp);
        DeleteDC(full_dc);
        ReleaseDC(hwnd, wnd_dc);

        if stage && (lines==0||stage_chroma(&pixels,cli_w as usize,cli_h as usize,row_stride)<0.10){
            return Err(format!("Actual loopback video stage screenshot is unavailable: {path}"));
        }
        if lines == 0 {
            return Err(format!("GetDIBits failed capturing {path}"));
        }
        if non_black < 0.05 || distinct < 4 {
            return Err(format!(
                "Blank/solid screenshot rejected for {path} ({}x{}, non_black={:.3}, distinct_luma={})",
                cli_w, cli_h, non_black, distinct
            ));
        }

        let file_size = (14 + 40 + pixel_bytes) as u32;
        let mut header = [0u8; 54];
        header[0] = b'B';
        header[1] = b'M';
        header[2..6].copy_from_slice(&file_size.to_le_bytes());
        header[10..14].copy_from_slice(&54u32.to_le_bytes());
        header[14..18].copy_from_slice(&40u32.to_le_bytes());
        header[18..22].copy_from_slice(&cli_w.to_le_bytes());
        header[22..26].copy_from_slice(&cli_h.to_le_bytes());
        header[26..28].copy_from_slice(&1u16.to_le_bytes());
        header[28..30].copy_from_slice(&24u16.to_le_bytes());
        header[34..38].copy_from_slice(&(pixel_bytes as u32).to_le_bytes());

        let mut f = File::create(path).map_err(|e| format!("create bmp failed: {e}"))?;
        f.write_all(&header).map_err(|e| format!("write header failed: {e}"))?;
        f.write_all(&pixels).map_err(|e| format!("write pixels failed: {e}"))?;
        Ok(CaptureSummary {
            width: cli_w as u32,
            height: cli_h as u32,
            non_black_ratio: non_black,
            distinct_luma_buckets: distinct,
        })
    }
}
