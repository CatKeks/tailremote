// TailRemote Native Studio Shell v2 — Clean Flow State Model (No Fake Rooms/Users)
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).

use crate::meters::{db_to_linear, StereoMeterState};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenMode {
    Home,
    Preflight,
    Session,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarTab {
    Participants,
    Audio,
    Chat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsTab {
    Audio,
    Video,
    Network,
    Permissions,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioCodecMode {
    Pcm,
    Opus,
    Hybrid,
}

impl AudioCodecMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pcm => "PCM",
            Self::Opus => "Opus",
            Self::Hybrid => "Hybrid",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    Talkback,
    MusicDaw,
    AuxDemo,
}

#[derive(Clone, Debug)]
pub struct AudioSourceRow {
    pub id: u32,
    pub owner_name: String,
    pub label: String,
    pub detail: String,
    pub kind: SourceKind,
    pub is_live_ffi: bool,
    pub muted: bool,
    pub solo: bool,
    pub gain_db: f32, // -60.0 ..= +6.0
    pub meter: StereoMeterState,
}

impl AudioSourceRow {
    pub fn effective_gain_linear(&self, any_solo: bool) -> f32 {
        if self.muted {
            return 0.0;
        }
        if any_solo && !self.solo {
            return 0.0;
        }
        db_to_linear(self.gain_db)
    }
}

#[derive(Clone, Debug)]
pub struct AudioSettings {
    pub sample_rate: u32,         // 44100 or 48000
    pub bit_depth: u16,           // 16 or 24
    pub codec_mode: AudioCodecMode,
    pub buffer_ms: u32,           // 20, 40, 80, 120 (Advanced)
    pub force_sw_decode: bool,
    pub use_null_audio_ci: bool,
    pub demo_video_width: u32,    // 640 or 1280
    pub demo_video_height: u32,   // 368 or 720
    pub demo_fps: u32,            // 30 or 60
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            sample_rate: 48000,
            bit_depth: 24,
            codec_mode: AudioCodecMode::Hybrid,
            buffer_ms: 40,
            force_sw_decode: false,
            use_null_audio_ci: false,
            demo_video_width: 640,
            demo_video_height: 368,
            demo_fps: 60,
        }
    }
}

impl AudioSettings {
    pub fn requested_format_short(&self) -> String {
        format!(
            "{:.1} kHz / {}-bit ({})",
            self.sample_rate as f64 / 1000.0,
            self.bit_depth,
            self.codec_mode.label()
        )
    }

    pub fn honest_output_label(&self, actual_device_name: &str) -> String {
        if self.use_null_audio_ci {
            "Null Paced (CI Only — no physical WASAPI)".to_string()
        } else if !actual_device_name.is_empty() {
            actual_device_name.to_string()
        } else {
            "Default Windows Audio (WASAPI Shared/Event)".to_string()
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct FfiTelemetry {
    pub running: bool,
    pub gpu_adapter: String,
    pub active_decode_path: String,
    pub audio_device_name: String,
    pub actual_audio_format: String,
    pub audio_mix_format: String,
    pub achieved_fps: f64,
    pub decode_p50_ms: f64,
    pub render_p50_ms: f64,
    pub frames_decoded: u64,
    pub frames_rendered: u64,
    pub audio_frames_rendered: u64,
    pub steady_underruns: u64,
    pub total_underruns: u64,
    pub physical_hw_verified: bool,
    pub cpu_percent: f64,
    pub working_set_mb: f64,
    pub private_bytes_mb: f64,
    pub last_error: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomeFocusTarget {
    None,
    HostButton,
    JoinInput,
    PreflightButton,
    StartDemoButton,
}

impl HomeFocusTarget {
    pub fn next(self) -> Self {
        match self {
            Self::None => Self::HostButton,
            Self::HostButton => Self::JoinInput,
            Self::JoinInput => Self::PreflightButton,
            Self::PreflightButton => Self::StartDemoButton,
            Self::StartDemoButton => Self::HostButton,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum UiAction {
    // Navigation & lifecycle
    GoHome,
    OpenPreflight,
    StartLocalDemo,
    EndSession,

    // Session chrome & sidebar (closed by default)
    ToggleSidebarTab(SidebarTab),
    CloseSidebar,
    ToggleDiagnosticsHud,
    ToggleFullscreen,
    CycleHomeFocus,
    ActivateFocusedHomeControl,
    EscapeKey,

    // Separate native dialogs / floating mixer
    OpenInviteWindow,
    CloseInviteWindow,
    CopyInviteDemoLink,
    OpenSettingsWindow(SettingsTab),
    CloseSettingsWindow,
    SelectSettingsTab(SettingsTab),
    ToggleFloatingMixer,
    CloseFloatingMixer,
    ToggleFloatingMixerPin,

    // Mixer controls
    ToggleSourceMute(u32),
    ToggleSourceSolo(u32),
    SetSourceGainDb(u32, f32),
    AddDemoAudioSource,
    OpenSourceSettings(u32),

    // Settings controls
    SetSampleRate(u32),
    SetBitDepth(u16),
    SetCodecMode(AudioCodecMode),
    SetBufferMs(u32),
    ToggleForceSwDecode,
    SetDemoResolution(u32, u32),
    ApplySettings,

    // Explicit honest disabled/offline controls
    JoinCodeChanged(char),
    JoinCodeBackspace,
    AttemptJoinOffline,
    AttemptHostOffline,
    DisabledFeatureNotice(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionEffect {
    None,
    Repaint,
    RelayoutAndRepaint,
    StartDemo,
    StopDemoAndGoHome,
    RestartDemo,
    ToggleFullscreen,
    SyncDialogs,
    CopyDemoInviteToClipboard,
}

pub struct StudioAppState {
    pub screen: ScreenMode,
    pub join_code_input: String,
    pub focus_join_input: bool,
    pub home_focus: HomeFocusTarget,

    // Session sidebar (closed by default!) and diagnostics HUD (hidden by default!)
    pub sidebar_open: bool,
    pub sidebar_tab: SidebarTab,
    pub diagnostics_visible: bool,
    pub fullscreen: bool,

    // Separate native dialogs / floating tool window state
    pub invite_open: bool,
    pub invite_copied_feedback: bool,
    pub settings_open: bool,
    pub settings_tab: SettingsTab,
    pub settings_focus_source_id: Option<u32>,
    pub settings_dirty_restart: bool,
    pub floating_mixer_open: bool,
    pub floating_mixer_pinned: bool,

    // Preflight advanced toggle
    pub preflight_advanced_open: bool,

    // Real audio sources grouped by participant ("You (Local Demo)" only — zero fake collaborators!)
    pub audio_sources: Vec<AudioSourceRow>,
    next_source_id: u32,

    // Settings & honest FFI telemetry
    pub settings: AudioSettings,
    pub telemetry: FfiTelemetry,
    pub status_notice: String,
    pub loopback_demo: bool,
    pub loopback_status: String,
    pub dirty: bool,
}

impl Default for StudioAppState {
    fn default() -> Self {
        Self::new()
    }
}

impl StudioAppState {
    pub fn new() -> Self {
        let audio_sources = vec![
            AudioSourceRow {
                id: 1,
                owner_name: "You (Local Demo)".to_string(),
                label: "Talkback".to_string(),
                detail: "Off — mic capture disabled".to_string(),
                kind: SourceKind::Talkback,
                is_live_ffi: false,
                muted: true,
                solo: false,
                gain_db: 0.0,
                meter: StereoMeterState::default(),
            },
            AudioSourceRow {
                id: 2,
                owner_name: "You (Local Demo)".to_string(),
                label: "Music / DAW".to_string(),
                detail: "Local Synthetic PCM (FFI)".to_string(),
                kind: SourceKind::MusicDaw,
                is_live_ffi: true,
                muted: false,
                solo: false,
                gain_db: 0.0,
                meter: StereoMeterState::default(),
            },
        ];

        Self {
            screen: ScreenMode::Home,
            join_code_input: String::new(),
            focus_join_input: false,
            home_focus: HomeFocusTarget::None,
            sidebar_open: false, // Closed by default so remote screen gets maximum area
            sidebar_tab: SidebarTab::Audio,
            diagnostics_visible: false, // Hidden by default; toggled via Stats / Ctrl+D
            fullscreen: false,
            invite_open: false,
            invite_copied_feedback: false,
            settings_open: false,
            settings_tab: SettingsTab::Audio,
            settings_focus_source_id: None,
            settings_dirty_restart: false,
            floating_mixer_open: false,
            floating_mixer_pinned: true,
            preflight_advanced_open: true,
            audio_sources,
            next_source_id: 3,
            settings: AudioSettings::default(),
            telemetry: FfiTelemetry::default(),
            loopback_demo: false,
            loopback_status: String::new(),
            status_notice: "Local native shell ready. No network ports open.".to_string(),
            dirty: true,
        }
    }

    pub fn any_solo_active(&self) -> bool {
        self.audio_sources.iter().any(|s| s.solo)
    }

    pub fn effective_daw_output_gain(&self) -> f32 {
        let any_solo = self.any_solo_active();
        self.audio_sources
            .iter()
            .find(|s| s.kind == SourceKind::MusicDaw)
            .map(|s| s.effective_gain_linear(any_solo))
            .unwrap_or(1.0)
            .clamp(0.0, 2.0)
    }

    pub fn talkback_muted(&self) -> bool {
        self.audio_sources
            .iter()
            .find(|s| s.kind == SourceKind::Talkback)
            .map(|s| s.muted)
            .unwrap_or(true)
    }

    pub fn apply_action(&mut self, action: UiAction) -> ActionEffect {
        match action {
            UiAction::GoHome => {
                self.screen = ScreenMode::Home;
                self.sidebar_open = false;
                self.invite_open = false;
                self.floating_mixer_open = false;
                self.fullscreen = false;
                self.dirty = true;
                if self.telemetry.running {
                    return ActionEffect::StopDemoAndGoHome;
                }
                ActionEffect::SyncDialogs
            }
            UiAction::OpenPreflight => {
                self.screen = ScreenMode::Preflight;
                self.invite_open = false;
                self.dirty = true;
                ActionEffect::RelayoutAndRepaint
            }
            UiAction::StartLocalDemo => {
                self.screen = ScreenMode::Session;
                self.sidebar_open = false; // Default collapsed on entering Session
                self.settings_dirty_restart = false;
                self.dirty = true;
                self.status_notice = "Starting Local Demo via native C ABI DLL...".to_string();
                ActionEffect::StartDemo
            }
            UiAction::EndSession => {
                self.screen = ScreenMode::Home;
                self.sidebar_open = false;
                self.invite_open = false;
                self.floating_mixer_open = false;
                self.fullscreen = false;
                for s in &mut self.audio_sources {
                    s.meter.reset();
                }
                self.dirty = true;
                self.status_notice = "Local Demo ended.".to_string();
                ActionEffect::StopDemoAndGoHome
            }
            UiAction::ToggleSidebarTab(tab) => {
                if self.sidebar_open && self.sidebar_tab == tab {
                    self.sidebar_open = false;
                } else {
                    self.sidebar_open = true;
                    self.sidebar_tab = tab;
                    if tab == SidebarTab::Audio && self.floating_mixer_open {
                        // Prefer docked sidebar if user explicitly clicks Audio sidebar button
                        self.floating_mixer_open = false;
                    }
                }
                self.dirty = true;
                ActionEffect::SyncDialogs
            }
            UiAction::CloseSidebar => {
                if !self.sidebar_open {
                    return ActionEffect::None;
                }
                self.sidebar_open = false;
                self.dirty = true;
                ActionEffect::RelayoutAndRepaint
            }
            UiAction::ToggleDiagnosticsHud => {
                self.diagnostics_visible = !self.diagnostics_visible;
                self.dirty = true;
                ActionEffect::Repaint
            }
            UiAction::CycleHomeFocus => {
                if self.screen != ScreenMode::Home {
                    return ActionEffect::None;
                }
                self.home_focus = self.home_focus.next();
                self.focus_join_input = self.home_focus == HomeFocusTarget::JoinInput;
                self.dirty = true;
                ActionEffect::Repaint
            }
            UiAction::ActivateFocusedHomeControl => {
                if self.screen != ScreenMode::Home {
                    return ActionEffect::None;
                }
                match self.home_focus {
                    HomeFocusTarget::HostButton => self.apply_action(UiAction::AttemptHostOffline),
                    HomeFocusTarget::JoinInput => self.apply_action(UiAction::AttemptJoinOffline),
                    HomeFocusTarget::PreflightButton => self.apply_action(UiAction::OpenPreflight),
                    HomeFocusTarget::StartDemoButton => self.apply_action(UiAction::StartLocalDemo),
                    HomeFocusTarget::None => ActionEffect::None,
                }
            }
            UiAction::ToggleFullscreen => {
                if self.screen != ScreenMode::Session {
                    return ActionEffect::None;
                }
                self.fullscreen = !self.fullscreen;
                self.dirty = true;
                ActionEffect::ToggleFullscreen
            }
            UiAction::EscapeKey => {
                if self.invite_open {
                    self.invite_open = false;
                    self.dirty = true;
                    return ActionEffect::SyncDialogs;
                }
                if self.settings_open {
                    self.settings_open = false;
                    self.dirty = true;
                    return ActionEffect::SyncDialogs;
                }
                if self.fullscreen {
                    self.fullscreen = false;
                    self.dirty = true;
                    return ActionEffect::ToggleFullscreen;
                }
                if self.screen == ScreenMode::Preflight {
                    self.screen = ScreenMode::Home;
                    self.dirty = true;
                    return ActionEffect::RelayoutAndRepaint;
                }
                if self.sidebar_open {
                    self.sidebar_open = false;
                    self.dirty = true;
                    return ActionEffect::RelayoutAndRepaint;
                }
                ActionEffect::None
            }
            UiAction::OpenInviteWindow => {
                self.invite_open = true;
                self.invite_copied_feedback = false;
                self.dirty = true;
                ActionEffect::SyncDialogs
            }
            UiAction::CloseInviteWindow => {
                self.invite_open = false;
                self.dirty = true;
                ActionEffect::SyncDialogs
            }
            UiAction::CopyInviteDemoLink => {
                self.invite_copied_feedback = true;
                self.status_notice = "Copied demo placeholder preview (not a live session link).".to_string();
                self.dirty = true;
                ActionEffect::CopyDemoInviteToClipboard
            }
            UiAction::OpenSettingsWindow(tab) => {
                self.settings_open = true;
                self.settings_tab = tab;
                self.dirty = true;
                ActionEffect::SyncDialogs
            }
            UiAction::CloseSettingsWindow => {
                self.settings_open = false;
                self.settings_focus_source_id = None;
                self.dirty = true;
                ActionEffect::SyncDialogs
            }
            UiAction::SelectSettingsTab(tab) => {
                if self.settings_tab == tab {
                    return ActionEffect::None;
                }
                self.settings_tab = tab;
                self.dirty = true;
                ActionEffect::Repaint
            }
            UiAction::ToggleFloatingMixer => {
                self.floating_mixer_open = !self.floating_mixer_open;
                if self.floating_mixer_open {
                    // Collapse docked sidebar so video stage gets full width while floating mixer is open
                    self.sidebar_open = false;
                }
                self.dirty = true;
                ActionEffect::SyncDialogs
            }
            UiAction::CloseFloatingMixer => {
                self.floating_mixer_open = false;
                self.dirty = true;
                ActionEffect::SyncDialogs
            }
            UiAction::ToggleFloatingMixerPin => {
                self.floating_mixer_pinned = !self.floating_mixer_pinned;
                self.dirty = true;
                ActionEffect::SyncDialogs
            }
            UiAction::ToggleSourceMute(id) => {
                if let Some(src) = self.audio_sources.iter_mut().find(|s| s.id == id) {
                    src.muted = !src.muted;
                    self.dirty = true;
                    return ActionEffect::Repaint;
                }
                ActionEffect::None
            }
            UiAction::ToggleSourceSolo(id) => {
                if let Some(src) = self.audio_sources.iter_mut().find(|s| s.id == id) {
                    src.solo = !src.solo;
                    self.dirty = true;
                    return ActionEffect::Repaint;
                }
                ActionEffect::None
            }
            UiAction::SetSourceGainDb(id, val) => {
                if let Some(src) = self.audio_sources.iter_mut().find(|s| s.id == id) {
                    let clamped = val.clamp(-60.0, 6.0);
                    if (clamped - src.gain_db).abs() > 0.01 {
                        src.gain_db = clamped;
                        self.dirty = true;
                        return ActionEffect::Repaint;
                    }
                }
                ActionEffect::None
            }
            UiAction::AddDemoAudioSource => {
                if self.audio_sources.len() >= 6 {
                    self.status_notice = "Demo source limit reached (6 rows).".to_string();
                    self.dirty = true;
                    return ActionEffect::Repaint;
                }
                let id = self.next_source_id;
                self.next_source_id += 1;
                self.audio_sources.push(AudioSourceRow {
                    id,
                    owner_name: "You (Local Demo)".to_string(),
                    label: format!("Audio Source {}", id - 1),
                    detail: "Disabled — capture not connected".to_string(),
                    kind: SourceKind::AuxDemo,
                    is_live_ffi: false,
                    muted: true,
                    solo: false,
                    gain_db: 0.0,
                    meter: StereoMeterState::default(),
                });
                self.status_notice = "Added placeholder audio source row (device capture disabled).".to_string();
                self.dirty = true;
                ActionEffect::Repaint
            }
            UiAction::OpenSourceSettings(id) => {
                self.settings_open = true;
                self.settings_tab = SettingsTab::Audio;
                self.settings_focus_source_id = Some(id);
                self.dirty = true;
                ActionEffect::SyncDialogs
            }
            UiAction::SetSampleRate(rate) => {
                if (rate == 44100 || rate == 48000) && self.settings.sample_rate != rate {
                    self.settings.sample_rate = rate;
                    self.settings_dirty_restart = self.telemetry.running;
                    self.dirty = true;
                    return ActionEffect::Repaint;
                }
                ActionEffect::None
            }
            UiAction::SetBitDepth(bits) => {
                if (bits == 16 || bits == 24) && self.settings.bit_depth != bits {
                    self.settings.bit_depth = bits;
                    self.settings_dirty_restart = self.telemetry.running;
                    self.dirty = true;
                    return ActionEffect::Repaint;
                }
                ActionEffect::None
            }
            UiAction::SetCodecMode(mode) => {
                if self.settings.codec_mode != mode {
                    self.settings.codec_mode = mode;
                    self.dirty = true;
                    return ActionEffect::Repaint;
                }
                ActionEffect::None
            }
            UiAction::SetBufferMs(ms) => {
                if matches!(ms, 20 | 40 | 80 | 120) && self.settings.buffer_ms != ms {
                    self.settings.buffer_ms = ms;
                    self.settings_dirty_restart = self.telemetry.running;
                    self.dirty = true;
                    return ActionEffect::Repaint;
                }
                ActionEffect::None
            }
            UiAction::ToggleForceSwDecode => {
                self.settings.force_sw_decode = !self.settings.force_sw_decode;
                self.settings_dirty_restart = self.telemetry.running;
                self.dirty = true;
                ActionEffect::Repaint
            }
            UiAction::SetDemoResolution(w, h) => {
                if (self.settings.demo_video_width != w || self.settings.demo_video_height != h)
                    && w >= 320
                    && h >= 240
                {
                    self.settings.demo_video_width = w;
                    self.settings.demo_video_height = h;
                    self.settings_dirty_restart = self.telemetry.running;
                    self.dirty = true;
                    return ActionEffect::Repaint;
                }
                ActionEffect::None
            }
            UiAction::ApplySettings => {
                let need_restart = self.telemetry.running && self.settings_dirty_restart;
                self.settings_dirty_restart = false;
                self.dirty = true;
                if need_restart {
                    self.status_notice = format!("Reconfiguring Local Demo ({})...", self.settings.requested_format_short());
                    ActionEffect::RestartDemo
                } else {
                    self.status_notice = format!("Saved profile: {}.", self.settings.requested_format_short());
                    ActionEffect::Repaint
                }
            }
            UiAction::JoinCodeChanged(ch) => {
                if self.join_code_input.len() < 64 && !ch.is_control() {
                    self.join_code_input.push(ch);
                    self.dirty = true;
                    return ActionEffect::Repaint;
                }
                ActionEffect::None
            }
            UiAction::JoinCodeBackspace => {
                if self.join_code_input.pop().is_some() {
                    self.dirty = true;
                    return ActionEffect::Repaint;
                }
                ActionEffect::None
            }
            UiAction::AttemptJoinOffline => {
                self.status_notice = "Join disabled: network transport is not connected in this prototype.".to_string();
                self.dirty = true;
                ActionEffect::Repaint
            }
            UiAction::AttemptHostOffline => {
                self.status_notice = "Live hosting requires transport integration; use Preflight -> Start Local Demo.".to_string();
                self.screen = ScreenMode::Preflight;
                self.dirty = true;
                ActionEffect::RelayoutAndRepaint
            }
            UiAction::DisabledFeatureNotice(msg) => {
                self.status_notice = format!("{msg} — disabled in local shell prototype (no capture/network).");
                self.dirty = true;
                ActionEffect::Repaint
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clean_initial_state_no_fake_rooms_or_users() {
        let app = StudioAppState::new();
        assert_eq!(app.screen, ScreenMode::Home);
        assert!(!app.sidebar_open, "sidebar must be collapsed by default");
        assert!(!app.diagnostics_visible, "diagnostics debug HUD must be off by default");
        assert_eq!(app.audio_sources.len(), 2);
        assert!(app.audio_sources.iter().all(|s| s.owner_name == "You (Local Demo)"));
        assert_eq!(app.audio_sources[0].kind, SourceKind::Talkback);
        assert_eq!(app.audio_sources[1].kind, SourceKind::MusicDaw);
    }

    #[test]
    fn test_home_keyboard_focus_and_diagnostics_toggle() {
        let mut app = StudioAppState::new();
        assert_eq!(app.home_focus, HomeFocusTarget::None);
        app.apply_action(UiAction::CycleHomeFocus);
        assert_eq!(app.home_focus, HomeFocusTarget::HostButton);
        app.apply_action(UiAction::CycleHomeFocus);
        assert_eq!(app.home_focus, HomeFocusTarget::JoinInput);
        assert!(app.focus_join_input);
        app.apply_action(UiAction::CycleHomeFocus);
        assert_eq!(app.home_focus, HomeFocusTarget::PreflightButton);
        assert!(!app.focus_join_input);
        assert_eq!(app.apply_action(UiAction::ActivateFocusedHomeControl), ActionEffect::RelayoutAndRepaint);
        assert_eq!(app.screen, ScreenMode::Preflight);

        assert!(!app.diagnostics_visible);
        app.apply_action(UiAction::ToggleDiagnosticsHud);
        assert!(app.diagnostics_visible);
        app.apply_action(UiAction::ToggleDiagnosticsHud);
        assert!(!app.diagnostics_visible);
    }

    #[test]
    fn test_flow_home_preflight_session_modals_and_floating_mixer() {
        let mut app = StudioAppState::new();

        // Home -> Preflight -> Session (sidebar closed by default)
        assert_eq!(app.apply_action(UiAction::OpenPreflight), ActionEffect::RelayoutAndRepaint);
        assert_eq!(app.screen, ScreenMode::Preflight);

        assert_eq!(app.apply_action(UiAction::StartLocalDemo), ActionEffect::StartDemo);
        assert_eq!(app.screen, ScreenMode::Session);
        assert!(!app.sidebar_open);
        app.telemetry.running = true;

        // Open Mixer sidebar -> Pop out floating mixer (auto-collapses docked sidebar)
        assert_eq!(app.apply_action(UiAction::ToggleSidebarTab(SidebarTab::Audio)), ActionEffect::SyncDialogs);
        assert!(app.sidebar_open);
        assert_eq!(app.apply_action(UiAction::ToggleFloatingMixer), ActionEffect::SyncDialogs);
        assert!(app.floating_mixer_open);
        assert!(!app.sidebar_open);

        // Add audio source + open source settings -> jumps to Settings Audio tab
        assert_eq!(app.apply_action(UiAction::AddDemoAudioSource), ActionEffect::Repaint);
        assert_eq!(app.audio_sources.len(), 3);
        assert_eq!(app.apply_action(UiAction::OpenSourceSettings(2)), ActionEffect::SyncDialogs);
        assert!(app.settings_open);
        assert_eq!(app.settings_tab, SettingsTab::Audio);

        // Change sample rate + Apply -> RestartDemo
        app.apply_action(UiAction::SetSampleRate(44100));
        assert!(app.settings_dirty_restart);
        assert_eq!(app.apply_action(UiAction::ApplySettings), ActionEffect::RestartDemo);

        // Open Invite -> Escape closes Invite first, then Settings
        app.apply_action(UiAction::OpenInviteWindow);
        assert!(app.invite_open);
        app.apply_action(UiAction::EscapeKey);
        assert!(!app.invite_open);
        assert!(app.settings_open);
        app.apply_action(UiAction::EscapeKey);
        assert!(!app.settings_open);

        // End session returns cleanly to Home
        assert_eq!(app.apply_action(UiAction::EndSession), ActionEffect::StopDemoAndGoHome);
        assert_eq!(app.screen, ScreenMode::Home);
        assert!(!app.floating_mixer_open);
    }

    #[test]
    fn test_honest_null_audio_output_label() {
        let mut s = AudioSettings::default();
        assert!(s.honest_output_label("Steinberg UR12").contains("Steinberg UR12"));
        s.use_null_audio_ci = true;
        let lbl = s.honest_output_label("Steinberg UR12");
        assert!(lbl.contains("Null Paced"), "must report null backend honestly: {lbl}");
    }

    #[test]
    fn test_mixer_gain_mute_solo() {
        let mut app = StudioAppState::new();
        assert!((app.effective_daw_output_gain() - 1.0).abs() < 1e-4);
        app.apply_action(UiAction::ToggleSourceMute(2));
        assert_eq!(app.effective_daw_output_gain(), 0.0);
        app.apply_action(UiAction::ToggleSourceMute(2));
        app.apply_action(UiAction::ToggleSourceSolo(1)); // Solo Talkback mutes DAW
        assert_eq!(app.effective_daw_output_gain(), 0.0);
        app.apply_action(UiAction::ToggleSourceSolo(2)); // Solo DAW too -> audible
        assert!((app.effective_daw_output_gain() - 1.0).abs() < 1e-4);
    }
}
