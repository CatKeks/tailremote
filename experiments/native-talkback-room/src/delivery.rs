// SPDX-License-Identifier: AGPL-3.0-or-later
//! Independent, in-process voice output. No media devices, sockets, or
//! program-audio references. A real network bridge needs authenticated
//! membership/revision control and receiver-local generation fences.
use opus::{Application, Bitrate, Channels, Decoder, Encoder};
use crate::room::{MemberLease, MixFrame, Room, FRAME_SAMPLES, SAMPLE_RATE};

pub const DOWNLINK_BYTES: usize = 80; // mono 32kb/s CBR, 20ms
#[derive(Clone, Debug)]
pub struct VoiceDatagram {
    pub listener: MemberLease,
    pub tick: u64,
    pub revision: u64,
    pub payload: Vec<u8>,
}
pub struct VoiceFrame {
    pub listener: MemberLease,
    pub tick: u64,
    pub revision: u64,
    pub samples: [i16; FRAME_SAMPLES],
}
impl VoiceFrame {
    /// Final boundary in this single-process fixture. Already-played audio
    /// cannot be recalled. A real remote renderer needs its own fence.
    pub fn valid_for_playout(&self, room: &Room) -> bool {
        room.output_valid(self.listener, self.tick, self.revision)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Lane {
    Control,
    Talkback,
    Program,
}
/// Side-effect-free contract for a future shared carrier worker. Caller
/// supplies only already-authorized, ready candidates. Program PCM/Opus
/// preference never enters this decision. No network QoS claim.
pub fn next_lane(control_ready: bool, voice_ready: bool, program_ready: bool) -> Option<Lane> {
    if control_ready { Some(Lane::Control) }
    else if voice_ready { Some(Lane::Talkback) }
    else if program_ready { Some(Lane::Program) }
    else { None }
}

pub struct VoiceSender {
    listener: MemberLease,
    last: Option<(u64, u64)>, // (room revision, room tick), replay fence
    encoder: Option<Encoder>,
}
impl VoiceSender {
    pub fn new(listener: MemberLease) -> Self {
        Self { listener, last: None, encoder: None }
    }
    /// Synchronously encode at the send boundary, never hold queued contents.
    /// No bytes when no other authorized contributors; reset codec state on
    /// revision changes, gaps, or failure to avoid tails crossing revocation.
    pub fn encode_at_send(&mut self, room: &Room, mix: &MixFrame) -> Option<VoiceDatagram> {
        if mix.listener != self.listener ||
            !room.mix_valid(mix) {
            return None;
        }
        let key = (mix.revision, mix.tick);
        if self.last.is_some_and(|last| key <= last) { return None; }
        let contiguous = self.last.is_some_and(|(r,t)| r == key.0 && t.checked_add(1) == Some(key.1));
        self.last = Some(key);
        if !contiguous || mix.contributors == 0 { self.encoder = None; }
        if mix.contributors == 0 { return None; }
        if self.encoder.is_none() {
            let mut codec = Encoder::new(SAMPLE_RATE as u32, Channels::Mono, Application::Voip).ok()?;
            codec.set_bitrate(Bitrate::Bits(32_000)).ok()?;
            codec.set_vbr(false).ok()?;
            self.encoder = Some(codec);
        }
        let mut bytes = vec![0u8; DOWNLINK_BYTES];
        let result = self.encoder.as_mut()?.encode(&mix.samples, &mut bytes);
        match result {
            Ok(n) if n == DOWNLINK_BYTES => {
                if !room.mix_valid(mix) { self.encoder = None; return None; }
                Some(VoiceDatagram { listener: mix.listener, tick: mix.tick, revision: mix.revision, payload: bytes })
            }
            _ => { self.encoder = None; None }
        }
    }
}
pub struct VoiceReceiver {
    listener: MemberLease,
    last: Option<(u64, u64)>,
    decoder: Option<Decoder>,
}
impl VoiceReceiver {
    pub fn new(listener: MemberLease) -> Self {
        Self { listener, last: None, decoder: None }
    }
    /// The listener gets only the host's emitted mix-minus. This typed
    /// fixture assumes an authenticated host, not arbitrary peer bytes.
    pub fn decode_at_playout(&mut self, room: &Room, packet: &VoiceDatagram) -> Option<VoiceFrame> {
        if packet.listener != self.listener ||
            !room.output_valid(packet.listener, packet.tick, packet.revision) {
            return None;
        }
        let key = (packet.revision, packet.tick);
        if self.last.is_some_and(|last| key <= last) { return None; }
        if packet.payload.len() != DOWNLINK_BYTES ||
            opus::packet::get_nb_channels(&packet.payload).ok()? != Channels::Mono ||
            opus::packet::get_nb_samples(&packet.payload, SAMPLE_RATE).ok()? != FRAME_SAMPLES ||
            !opus::packet::parse(&packet.payload).is_ok_and(|p|
                !p.frames.is_empty() && p.frames.iter().all(|f| !f.is_empty())) {
            return None;
        }
        let contiguous = self.last.is_some_and(|(r,t)| r == key.0 && t.checked_add(1) == Some(key.1));
        if !contiguous { self.decoder = None; }
        if self.decoder.is_none() {
            self.decoder = Decoder::new(SAMPLE_RATE as u32, Channels::Mono).ok();
        }
        let dec = self.decoder.as_mut()?;
        if dec.get_nb_samples(&packet.payload).ok()? != FRAME_SAMPLES { return None; }
        let mut samples = [0i16; FRAME_SAMPLES];
        self.last = Some(key);
        if dec.decode(&packet.payload, &mut samples, false).ok() != Some(FRAME_SAMPLES) ||
            !room.output_valid(packet.listener, packet.tick, packet.revision) {
            self.decoder = None;
            return None;
        }
        Some(VoiceFrame { listener: packet.listener, tick: packet.tick, revision: packet.revision, samples })
    }
}
