// TailRemote Native Studio Shell — Application State, Mixer, Settings & Actions
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).

use crate::meters::{db_to_linear, StereoMeterState};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenMode {
    HomeRooms,
    Session,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RightPanelTab {
    Participants,
    Chat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DemoRouteState {
    Offline,
    DirectDemo,
    RelayDemo,
}

impl DemoRouteState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Offline => "OFFLINE (DEMO)",
            Self::DirectDemo => "Direct [DEMO]",
            Self::RelayDemo => "Relay [DEMO]",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Offline => Self::DirectDemo,
            Self::DirectDemo => Self::RelayDemo,
            Self::RelayDemo => Self::Offline,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioCodecTarget {
    Pcm,
    Opus,
    Hybrid,
}

impl AudioCodecTarget {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pcm => "PCM",
            Self::Opus => "Opus",
            Self::Hybrid => "Hybrid",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DemoCodecIntegrity {
    PcmExact,
    FecRecovery,
    OpusRepair,
}

impl DemoCodecIntegrity {
    pub fn label(self) -> &'static str {
        match self {
            Self::PcmExact => "PCM exact [DEMO]",
            Self::FecRecovery => "FEC [DEMO]",
            Self::OpusRepair => "Opus repair [DEMO]",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::PcmExact => Self::FecRecovery,
            Self::FecRecovery => Self::OpusRepair,
            Self::OpusRepair => Self::PcmExact,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelKind {
    MusicDaw,
    Talkback,
    Monitor,
    ParticipantA,
    ParticipantB,
}

#[derive(Clone, Debug)]
pub struct MixerChannel {
    pub kind: ChannelKind,
    pub name: &'static str,
    pub subtitle: &'static str,
    pub is_live_ffi: bool,
    pub muted: bool,
    pub solo: bool,
    pub gain_db: f32, // -60.0 ..= +6.0
    pub meter: StereoMeterState,
}

impl MixerChannel {
    pub fn effective_gain_linear(&self, any_solo: bool) -> f32 {
        if self.muted {
            return 0.0;
        }
        if any_solo && !self.solo && self.kind != ChannelKind::Monitor {
            return 0.0;
        }
        db_to_linear(self.gain_db)
    }
}

#[derive(Clone, Debug)]
pub struct DemoRoomEntry {
    pub name: &'static str,
    pub host_summary: &'static str,
    pub format_summary: &'static str,
    pub is_local_synthetic: bool,
    pub status_badge: &'static str,
}

#[derive(Clone, Debug)]
pub struct AudioSettings {
    pub sample_rate: u32,       // 44100 or 48000
    pub bit_depth: u16,         // 16 or 24
    pub codec_target: AudioCodecTarget,
    pub demo_integrity: DemoCodecIntegrity,
    pub force_sw_decode: bool,
    pub use_null_audio_ci: bool,
    pub source_name: &'static str,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            sample_rate: 48000,
            bit_depth: 24,
            codec_target: AudioCodecTarget::Hybrid,
            demo_integrity: DemoCodecIntegrity::PcmExact,
            force_sw_decode: false,
            use_null_audio_ci: false,
            source_name: "Synthetic PCM Generator (Local)",
        }
    }
}

impl AudioSettings {
    pub fn requested_audio_label(&self) -> String {
        format!(
            "{:.1}k/{}b {}",
            self.sample_rate as f64 / 1000.0,
            self.bit_depth,
            self.codec_target.label()
        )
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum UiAction {
    OpenHome,
    OpenSession,
    ToggleDemoPlayback,
    StartDemoPlayback,
    StopDemoPlayback,
    ToggleRightPanel,
    SelectRightTab(RightPanelTab),
    ToggleCompactMode,
    ToggleFullscreen,
    ToggleSettings,
    CloseOverlaysOrFullscreen,
    CycleDemoRoute,
    CycleDemoCodecIntegrity,
    SetSampleRate(u32),
    SetBitDepth(u16),
    SetCodecTarget(AudioCodecTarget),
    ToggleForceSwDecode,
    ApplyAudioSettingsAndRestart,
    ToggleMute(usize),
    ToggleSolo(usize),
    AdjustGainDb(usize, f32),
    SetGainDb(usize, f32),
    TriggerPlaceholderControl(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionEffect {
    None,
    Repaint,
    StartDemo,
    StopDemo,
    RestartDemo,
    ToggleFullscreen,
    RelayoutAndRepaint,
}

pub struct StudioAppState {
    pub screen: ScreenMode,
    pub right_panel_open: bool,
    pub right_tab: RightPanelTab,
    pub compact_mode: bool,
    pub fullscreen: bool,
    pub settings_open: bool,
    pub settings_dirty_restart: bool,
    pub demo_route: DemoRouteState,
    pub audio_settings: AudioSettings,
    pub channels: Vec<MixerChannel>,
    pub rooms: Vec<DemoRoomEntry>,
    pub telemetry: FfiTelemetry,
    pub status_notice: String,
    pub dirty: bool,
}

impl Default for StudioAppState {
    fn default() -> Self {
        Self::new()
    }
}

impl StudioAppState {
    pub fn new() -> Self {
        let channels = vec![
            MixerChannel {
                kind: ChannelKind::MusicDaw,
                name: "Music / DAW",
                subtitle: "FFI Synth PCM",
                is_live_ffi: true,
                muted: false,
                solo: false,
                gain_db: 0.0,
                meter: StereoMeterState::default(),
            },
            MixerChannel {
                kind: ChannelKind::Talkback,
                name: "Talkback",
                subtitle: "DEMO (No Mic)",
                is_live_ffi: false,
                muted: true,
                solo: false,
                gain_db: -6.0,
                meter: StereoMeterState::default(),
            },
            MixerChannel {
                kind: ChannelKind::Monitor,
                name: "Monitor",
                subtitle: "WASAPI Out",
                is_live_ffi: true,
                muted: false,
                solo: false,
                gain_db: 0.0,
                meter: StereoMeterState::default(),
            },
            MixerChannel {
                kind: ChannelKind::ParticipantA,
                name: "Host (Cubase)",
                subtitle: "DEMO Offline",
                is_live_ffi: false,
                muted: false,
                solo: false,
                gain_db: 0.0,
                meter: StereoMeterState::default(),
            },
            MixerChannel {
                kind: ChannelKind::ParticipantB,
                name: "Guest",
                subtitle: "DEMO Offline",
                is_live_ffi: false,
                muted: false,
                solo: false,
                gain_db: -3.0,
                meter: StereoMeterState::default(),
            },
        ];

        let rooms = vec![
            DemoRoomEntry {
                name: "Local Synthetic Studio (FFI Demo)",
                host_summary: "Native C ABI DLL · H.264 D3D11 + WASAPI Shared/Event",
                format_summary: "48.0 kHz / 24-bit Stereo · Local Only (No Network)",
                is_local_synthetic: true,
                status_badge: "READY · LOCAL DEMO",
            },
            DemoRoomEntry {
                name: "Studio A — Cubase 14 Control Room",
                host_summary: "QUIC/PCM Hybrid Transport — In Progress (External Agent)",
                format_summary: "Target: 48.0 kHz / 24-bit Hybrid PCM+FEC+Opus",
                is_local_synthetic: false,
                status_badge: "DEMO · OFFLINE",
            },
            DemoRoomEntry {
                name: "Mastering Suite B — macOS Host",
                host_summary: "Remote Discovery & Auth — Not Connected",
                format_summary: "Target: 44.1 kHz / 24-bit Stereo",
                is_local_synthetic: false,
                status_badge: "DEMO · OFFLINE",
            },
        ];

        Self {
            screen: ScreenMode::HomeRooms,
            right_panel_open: true,
            right_tab: RightPanelTab::Participants,
            compact_mode: false,
            fullscreen: false,
            settings_open: false,
            settings_dirty_restart: false,
            demo_route: DemoRouteState::Offline,
            audio_settings: AudioSettings::default(),
            channels,
            rooms,
            telemetry: FfiTelemetry::default(),
            status_notice: "Local native shell ready. No network ports open; click Start Demo to run synthetic FFI A/V.".to_string(),
            dirty: true,
        }
    }

    pub fn any_solo_active(&self) -> bool {
        self.channels
            .iter()
            .any(|c| c.solo && c.kind != ChannelKind::Monitor)
    }

    /// Returns effective playback gain for Music/DAW combined with Master Monitor strip.
    pub fn effective_daw_output_gain(&self) -> f32 {
        let any_solo = self.any_solo_active();
        let daw = self
            .channels
            .iter()
            .find(|c| c.kind == ChannelKind::MusicDaw)
            .map(|c| c.effective_gain_linear(any_solo))
            .unwrap_or(1.0);
        let mon = self
            .channels
            .iter()
            .find(|c| c.kind == ChannelKind::Monitor)
            .map(|c| c.effective_gain_linear(false))
            .unwrap_or(1.0);
        (daw * mon).clamp(0.0, 2.0)
    }

    pub fn apply_action(&mut self, action: UiAction) -> ActionEffect {
        match action {
            UiAction::OpenHome => {
                if self.screen == ScreenMode::HomeRooms {
                    return ActionEffect::None;
                }
                self.screen = ScreenMode::HomeRooms;
                self.settings_open = false;
                self.dirty = true;
                if self.telemetry.running {
                    return ActionEffect::StopDemo;
                }
                ActionEffect::RelayoutAndRepaint
            }
            UiAction::OpenSession => {
                if self.screen == ScreenMode::Session {
                    return ActionEffect::None;
                }
                self.screen = ScreenMode::Session;
                self.dirty = true;
                ActionEffect::RelayoutAndRepaint
            }
            UiAction::ToggleDemoPlayback => {
                if self.telemetry.running {
                    self.apply_action(UiAction::StopDemoPlayback)
                } else {
                    self.apply_action(UiAction::StartDemoPlayback)
                }
            }
            UiAction::StartDemoPlayback => {
                self.screen = ScreenMode::Session;
                self.settings_open = false;
                self.settings_dirty_restart = false;
                self.dirty = true;
                self.status_notice = "Starting local synthetic H.264 + PCM demo via native C ABI DLL...".to_string();
                ActionEffect::StartDemo
            }
            UiAction::StopDemoPlayback => {
                self.dirty = true;
                self.status_notice = "Local synthetic demo stopped.".to_string();
                for ch in &mut self.channels {
                    ch.meter.reset();
                }
                ActionEffect::StopDemo
            }
            UiAction::ToggleRightPanel => {
                self.right_panel_open = !self.right_panel_open;
                self.dirty = true;
                ActionEffect::RelayoutAndRepaint
            }
            UiAction::SelectRightTab(tab) => {
                if self.right_tab == tab {
                    return ActionEffect::None;
                }
                self.right_tab = tab;
                self.dirty = true;
                ActionEffect::Repaint
            }
            UiAction::ToggleCompactMode => {
                self.compact_mode = !self.compact_mode;
                self.dirty = true;
                ActionEffect::RelayoutAndRepaint
            }
            UiAction::ToggleFullscreen => {
                self.fullscreen = !self.fullscreen;
                if self.fullscreen {
                    self.settings_open = false;
                }
                self.dirty = true;
                ActionEffect::ToggleFullscreen
            }
            UiAction::ToggleSettings => {
                self.settings_open = !self.settings_open;
                self.dirty = true;
                ActionEffect::RelayoutAndRepaint
            }
            UiAction::CloseOverlaysOrFullscreen => {
                if self.settings_open {
                    self.settings_open = false;
                    self.dirty = true;
                    return ActionEffect::RelayoutAndRepaint;
                }
                if self.fullscreen {
                    self.fullscreen = false;
                    self.dirty = true;
                    return ActionEffect::ToggleFullscreen;
                }
                ActionEffect::None
            }
            UiAction::CycleDemoRoute => {
                self.demo_route = self.demo_route.next();
                self.dirty = true;
                self.status_notice = format!("Transport indicator set to {} (no live network).", self.demo_route.label());
                ActionEffect::Repaint
            }
            UiAction::CycleDemoCodecIntegrity => {
                self.audio_settings.demo_integrity = self.audio_settings.demo_integrity.next();
                self.dirty = true;
                ActionEffect::Repaint
            }
            UiAction::SetSampleRate(rate) => {
                if (rate == 44100 || rate == 48000) && self.audio_settings.sample_rate != rate {
                    self.audio_settings.sample_rate = rate;
                    self.settings_dirty_restart = self.telemetry.running;
                    self.dirty = true;
                    return ActionEffect::Repaint;
                }
                ActionEffect::None
            }
            UiAction::SetBitDepth(bits) => {
                if (bits == 16 || bits == 24) && self.audio_settings.bit_depth != bits {
                    self.audio_settings.bit_depth = bits;
                    self.settings_dirty_restart = self.telemetry.running;
                    self.dirty = true;
                    return ActionEffect::Repaint;
                }
                ActionEffect::None
            }
            UiAction::SetCodecTarget(target) => {
                if self.audio_settings.codec_target != target {
                    self.audio_settings.codec_target = target;
                    self.dirty = true;
                    return ActionEffect::Repaint;
                }
                ActionEffect::None
            }
            UiAction::ToggleForceSwDecode => {
                self.audio_settings.force_sw_decode = !self.audio_settings.force_sw_decode;
                self.settings_dirty_restart = self.telemetry.running;
                self.dirty = true;
                ActionEffect::Repaint
            }
            UiAction::ApplyAudioSettingsAndRestart => {
                self.settings_dirty_restart = false;
                self.settings_open = false;
                self.dirty = true;
                if self.telemetry.running {
                    self.status_notice = format!(
                        "Reconfiguring native DLL to {}...",
                        self.audio_settings.requested_audio_label()
                    );
                    ActionEffect::RestartDemo
                } else {
                    self.status_notice = format!(
                        "Audio profile set to {} (will apply on Start Demo).",
                        self.audio_settings.requested_audio_label()
                    );
                    ActionEffect::RelayoutAndRepaint
                }
            }
            UiAction::ToggleMute(idx) => {
                if let Some(ch) = self.channels.get_mut(idx) {
                    ch.muted = !ch.muted;
                    self.dirty = true;
                    return ActionEffect::Repaint;
                }
                ActionEffect::None
            }
            UiAction::ToggleSolo(idx) => {
                if let Some(ch) = self.channels.get_mut(idx) {
                    if ch.kind != ChannelKind::Monitor {
                        ch.solo = !ch.solo;
                        self.dirty = true;
                        return ActionEffect::Repaint;
                    }
                }
                ActionEffect::None
            }
            UiAction::AdjustGainDb(idx, delta) => {
                if let Some(ch) = self.channels.get_mut(idx) {
                    let next = (ch.gain_db + delta).clamp(-60.0, 6.0);
                    if (next - ch.gain_db).abs() > 0.01 {
                        ch.gain_db = next;
                        self.dirty = true;
                        return ActionEffect::Repaint;
                    }
                }
                ActionEffect::None
            }
            UiAction::SetGainDb(idx, val) => {
                if let Some(ch) = self.channels.get_mut(idx) {
                    let next = val.clamp(-60.0, 6.0);
                    if (next - ch.gain_db).abs() > 0.01 {
                        ch.gain_db = next;
                        self.dirty = true;
                        return ActionEffect::Repaint;
                    }
                }
                ActionEffect::None
            }
            UiAction::TriggerPlaceholderControl(label) => {
                self.status_notice = format!("{label}: DEMO placeholder (not connected to live transport/capture).");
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
    fn test_mixer_mute_solo_and_gain_math() {
        let mut app = StudioAppState::new();
        assert!((app.effective_daw_output_gain() - 1.0).abs() < 1e-4);

        // Mute Music/DAW -> 0.0
        app.apply_action(UiAction::ToggleMute(0));
        assert_eq!(app.effective_daw_output_gain(), 0.0);
        app.apply_action(UiAction::ToggleMute(0));

        // Solo Talkback (idx 1) -> Music/DAW muted by solo isolation
        app.apply_action(UiAction::ToggleSolo(1));
        assert_eq!(app.effective_daw_output_gain(), 0.0);
        // Also solo Music/DAW -> audible again
        app.apply_action(UiAction::ToggleSolo(0));
        assert!((app.effective_daw_output_gain() - 1.0).abs() < 1e-4);

        // Monitor -6 dB trim -> ~0.501
        app.apply_action(UiAction::SetGainDb(2, -6.0));
        assert!((app.effective_daw_output_gain() - 0.5012).abs() < 0.01);
    }

    #[test]
    fn test_dirty_flag_and_noop_actions() {
        let mut app = StudioAppState::new();
        app.dirty = false;
        // Already on HomeRooms -> no-op
        assert_eq!(app.apply_action(UiAction::OpenHome), ActionEffect::None);
        assert!(!app.dirty);

        // Selecting same sample rate 48000 -> no-op
        assert_eq!(app.apply_action(UiAction::SetSampleRate(48000)), ActionEffect::None);
        assert!(!app.dirty);

        // Changing to 44100 -> repaint
        assert_eq!(app.apply_action(UiAction::SetSampleRate(44100)), ActionEffect::Repaint);
        assert!(app.dirty);
        assert_eq!(app.audio_settings.requested_audio_label(), "44.1k/24b Hybrid");
    }

    #[test]
    fn test_demo_lifecycle_and_restart_state() {
        let mut app = StudioAppState::new();
        assert_eq!(app.apply_action(UiAction::StartDemoPlayback), ActionEffect::StartDemo);
        assert_eq!(app.screen, ScreenMode::Session);
        app.telemetry.running = true;

        // Changing bit depth while running marks restart pending
        app.apply_action(UiAction::SetBitDepth(16));
        assert!(app.settings_dirty_restart);
        assert_eq!(app.apply_action(UiAction::ApplyAudioSettingsAndRestart), ActionEffect::RestartDemo);
        assert!(!app.settings_dirty_restart);

        // Switching back to Home stops active demo cleanly
        assert_eq!(app.apply_action(UiAction::OpenHome), ActionEffect::StopDemo);
    }
}
