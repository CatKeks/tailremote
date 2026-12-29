//! Isolated, synthetic talkback room policy and Opus router.
//! This is an in-process authorization model, NOT network authentication.
//! The caller must bind each membership to its authenticated connection and
//! Origin::Local to that participant's trusted local consent UI. Never accept
//! these fields from a remote request as proof of local authority. No device,
//! microphone, socket, program audio, file, or system mixer is opened here.
//! Room and LocalMic have a single mutable owner; a future concurrent host
//! must serialize ingress/revocation/mix and final output dispatch accordingly.

use opus::{packet, Application, Bitrate, Channels, Decoder, Encoder, Signal};

pub const SAMPLE_RATE: u32 = 48_000;
pub const FRAME_SAMPLES: usize = 960; // mono, precisely 20 ms
pub const MAX_MEMBERS: usize = 8; // fixed cap; at most 8*3 decoded frames
pub const QUEUE_SLOTS: usize = 3;
pub const VOICE_BITRATE: i32 = 32_000;
pub const MIN_PACKET_BYTES: usize = 60; // 24 kb/s CBR for 20 ms
pub const MAX_PACKET_BYTES: usize = 80; // 32 kb/s CBR for 20 ms

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Origin {
    Local,
    Remote,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct MemberLease {
    pub id: u64,
    pub epoch: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct MicLease {
    pub member: MemberLease,
    pub epoch: u64,
    /// Trusted room clock at enable. A packet's sequence is tick-start_tick.
    pub start_tick: u64,
}

/// Local-only authority tied to an explicitly selected input identity.
/// The identity is never put in TalkPacket or MixFrame.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct MicPermit {
    pub lease: MicLease,
    pub source_id: u64,
}

#[derive(Clone)]
pub struct TalkPacket {
    pub lease: MicLease,
    pub sequence: u64,
    pub tick: u64,
    pub payload: Vec<u8>,
}

/// A consumed-tick snapshot, not enduring playback authorization.
/// The dispatcher must recheck mix_valid at actual handoff. No outbound
/// frame is retained by Room. PCM here is decoded voice, never program audio.
pub struct MixFrame {
    pub listener: MemberLease,
    pub tick: u64,
    pub revision: u64,
    /// Number of authorized non-self sources with fresh decoded media and positive gain.
    pub contributors: usize,
    pub samples: [i16; FRAME_SAMPLES],
}

struct Queued {
    tick: u64,
    samples: [i16; FRAME_SAMPLES],
}

struct MicState {
    lease: MicLease,
    decoder: Decoder,
    // At most one packet per tick, within current..current+2.
    queue: [Option<Queued>; QUEUE_SLOTS],
    last_tick: Option<u64>,
}

struct Member {
    lease: MemberLease,
    selected_source: Option<u64>,
    mic: Option<MicState>,
    // Receiver's gains, keyed by exact currently occupied source slot.
    // Rejoining/replacing that source resets every listener's corresponding
    // slot to default; no old membership preference grants new authority.
    gains: [f32; MAX_MEMBERS],
}

pub struct Room {
    members: [Option<Member>; MAX_MEMBERS],
    /// Globally monotonic revision also supplies membership and mic epochs.
    /// On exhaustion, permanently fail closed rather than reuse an epoch.
    revision: u64,
    tick: u64,
    terminal: bool,
}

impl Default for Room {
    fn default() -> Self {
        Self::new()
    }
}

impl Room {
    pub fn new() -> Self {
        Self {
            members: std::array::from_fn(|_| None),
            revision: 0,
            tick: 0,
            terminal: false,
        }
    }

    pub fn current_tick(&self) -> u64 {
        self.tick
    }

    /// The caller performs authentication before opening this membership.
    /// A numeric participant ID may be reused, but the epoch never is.
    pub fn join(&mut self, id: u64) -> Option<MemberLease> {
        if id == 0 || self.terminal {
            return None;
        }
        let replacing = self.members.iter().position(|slot| {
            slot.as_ref().is_some_and(|member| member.lease.id == id)
        });
        let index = replacing.or_else(|| self.members.iter().position(Option::is_none))?;
        let epoch = self.bump()?;
        self.clear_slot(index);
        let lease = MemberLease { id, epoch };
        self.members[index] = Some(Member {
            lease,
            selected_source: None,
            mic: None,
            gains: [1.0; MAX_MEMBERS],
        });
        Some(lease)
    }

    pub fn member_valid(&self, member: MemberLease) -> bool {
        self.index(member).is_some()
    }

    /// Exact authenticated membership lifecycle; a delayed disconnect for
    /// the old membership cannot revoke a fresh rejoin with the same ID.
    pub fn disconnect(&mut self, member: MemberLease) -> bool {
        let Some(index) = self.index(member) else {
            return false;
        };
        if self.bump().is_none() {
            return false;
        }
        self.clear_slot(index);
        true
    }

    /// Explicit local source choice, even when reselecting the same device.
    /// Choice grants nothing; it purges the prior mic epoch and queued voice.
    pub fn select_source(&mut self, origin: Origin, member: MemberLease, source_id: u64) -> bool {
        if origin != Origin::Local || source_id == 0 {
            return false;
        }
        let Some(index) = self.index(member) else {
            return false;
        };
        if self.bump().is_none() {
            return false;
        }
        let slot = self.members[index].as_mut().expect("checked membership");
        slot.mic = None;
        slot.selected_source = Some(source_id);
        true
    }

    /// A fresh local enable after explicit source choice. New decoder, queue,
    /// start tick and mic epoch: no audio history survives a prior grant.
    pub fn enable_mic(&mut self, origin: Origin, member: MemberLease) -> Option<MicPermit> {
        if origin != Origin::Local {
            return None;
        }
        let index = self.index(member)?;
        let source_id = self.members[index].as_ref()?.selected_source?;
        let epoch = self.bump()?;
        let slot = self.members[index].as_mut()?;
        // Off first, including if codec initialization fails.
        slot.mic = None;
        let decoder = Decoder::new(SAMPLE_RATE, Channels::Mono).ok()?;
        let lease = MicLease {
            member,
            epoch,
            start_tick: self.tick,
        };
        slot.mic = Some(MicState {
            lease,
            decoder,
            queue: std::array::from_fn(|_| None),
            last_tick: None,
        });
        Some(MicPermit { lease, source_id })
    }

    pub fn mic_valid(&self, lease: MicLease) -> bool {
        self.index(lease.member)
            .and_then(|i| self.members[i].as_ref())
            .and_then(|m| m.mic.as_ref())
            .is_some_and(|mic| mic.lease == lease)
    }

    fn permit_valid(&self, permit: MicPermit) -> bool {
        let Some(index) = self.index(permit.lease.member) else {
            return false;
        };
        self.members[index]
            .as_ref()
            .is_some_and(|m| m.selected_source == Some(permit.source_id))
            && self.mic_valid(permit.lease)
    }

    /// Stop/mute/revoke EXACT mic authorization. Selection can remain for
    /// another explicit click, but neither a late packet nor a stale stop can
    /// resurrect/mute a different epoch. All decoder/queue history is dropped.
    pub fn revoke_mic(&mut self, origin: Origin, lease: MicLease) -> bool {
        if origin != Origin::Local || !self.mic_valid(lease) {
            return false;
        }
        let Some(index) = self.index(lease.member) else {
            return false;
        };
        if self.bump().is_none() {
            return false;
        }
        self.members[index].as_mut().expect("checked membership").mic = None;
        true
    }

    pub fn queued(&self, lease: MicLease) -> usize {
        if !self.mic_valid(lease) {
            return 0;
        }
        self.index(lease.member)
            .and_then(|i| self.members[i].as_ref())
            .and_then(|m| m.mic.as_ref())
            .map_or(0, |mic| mic.queue.iter().filter(|q| q.is_some()).count())
    }

    /// Receiver-local talkback mixer only; no program-audio input, and no
    /// influence on another receiver's gains. 0 is receiver-only mute, not
    /// permission to modify a speaker's independent local microphone grant.
    pub fn set_gain(
        &mut self,
        origin: Origin,
        listener: MemberLease,
        source: MemberLease,
        gain: f32,
    ) -> bool {
        if origin != Origin::Local
            || !gain.is_finite()
            || !(0.0..=2.0).contains(&gain)
            || listener == source
        {
            return false;
        }
        let (Some(li), Some(si)) = (self.index(listener), self.index(source)) else {
            return false;
        };
        if self.members[li].as_ref().expect("checked membership").gains[si] == gain {
            return true;
        }
        if self.bump().is_none() {
            return false;
        }
        self.members[li].as_mut().expect("checked membership").gains[si] = gain;
        true
    }

    /// The authenticated sender is supplied by the binding, not the packet.
    /// Reject mismatched consent, replay, stale/future time, wrong sequence,
    /// excess length, non-mono/wrong-duration and structurally invalid Opus
    /// before the stateful decoder. No PLC/FEC using old voice on missing
    /// packets, no retry buffering outside the fixed three-tick window.
    pub fn ingress(&mut self, authenticated_sender: MemberLease, talk: &TalkPacket) -> bool {
        if authenticated_sender != talk.lease.member
            || !self.mic_valid(talk.lease)
            || !self.tick_allowed(talk.tick)
            || talk.tick.checked_sub(talk.lease.start_tick) != Some(talk.sequence)
            || !(MIN_PACKET_BYTES..=MAX_PACKET_BYTES).contains(&talk.payload.len())
        {
            return false;
        }
        let Some(index) = self.index(authenticated_sender) else {
            return false;
        };
        let queue_index = (talk.tick % QUEUE_SLOTS as u64) as usize;
        let slot = self.members[index].as_mut().expect("checked membership");
        let mic = slot.mic.as_mut().expect("checked mic");
        if mic.last_tick.is_some_and(|last| talk.tick <= last)
            || mic.queue[queue_index].is_some()
        {
            return false;
        }
        if !valid_opus(&talk.payload) {
            return false;
        }
        let mut decoded = [0i16; FRAME_SAMPLES];
        if !matches!(
            mic.decoder.decode(&talk.payload, &mut decoded, false),
            Ok(FRAME_SAMPLES)
        ) {
            // Entropy-level corruption may only be detected by the decoder.
            // Fail closed on that epoch rather than reuse possibly mutated
            // codec state or publish previously queued voice. A new local
            // enable is required. Structural invalid packets never get here.
            slot.mic = None;
            let _ = self.bump();
            return false;
        }
        mic.last_tick = Some(talk.tick);
        mic.queue[queue_index] = Some(Queued {
            tick: talk.tick,
            samples: decoded,
        });
        true
    }

    /// Consume current room tick exactly once, return bounded receiver mixes
    /// without holding an outbound queue. Each listener hears other active
    /// talkback sources, with independent gains and saturation. Silence if a
    /// packet is absent or source is revoked; no self and no program route.
    pub fn mix_tick(&mut self) -> Vec<MixFrame> {
        if self.terminal {
            return Vec::new();
        }
        let Some(next_tick) = self.tick.checked_add(1) else {
            self.close();
            return Vec::new();
        };
        let tick = self.tick;
        let slot_index = (tick % QUEUE_SLOTS as u64) as usize;
        // Move at most one matching decoded frame per active source out of
        // its queue. No source frames are retained after this tick is mixed.
        let inputs: [Option<Queued>; MAX_MEMBERS] = std::array::from_fn(|index| {
            self.members[index]
                .as_mut()
                .and_then(|member| member.mic.as_mut())
                .and_then(|mic| mic.queue[slot_index].take())
                .filter(|queued| queued.tick == tick)
        });
        let mut output = Vec::with_capacity(MAX_MEMBERS);
        for (listener_index, member) in self.members.iter().enumerate() {
            let Some(listener) = member.as_ref() else {
                continue;
            };
            let mut sum = [0.0f64; FRAME_SAMPLES];
            let mut contributors = 0usize;
            for (source_index, source) in inputs.iter().enumerate() {
                if source_index == listener_index || listener.gains[source_index] == 0.0 {
                    continue;
                }
                let Some(source) = source.as_ref() else {
                    continue;
                };
                contributors += 1;
                let gain = f64::from(listener.gains[source_index]);
                for (acc, sample) in sum.iter_mut().zip(source.samples.iter()) {
                    *acc += f64::from(*sample) * gain;
                }
            }
            let samples = sum.map(|v| v.round().clamp(i16::MIN as f64, i16::MAX as f64) as i16);
            output.push(MixFrame {
                listener: listener.lease,
                tick,
                revision: self.revision,
                contributors,
                samples,
            });
        }
        self.tick = next_tick;
        output
    }

    /// Validate again at final delivery; any new control/membership event or
    /// newer mix invalidates old snapshots. Safe only inside the same
    /// serialized authority as actual output dispatch, not a remote token.
    pub fn mix_valid(&self, frame: &MixFrame) -> bool {
        self.output_valid(frame.listener, frame.tick, frame.revision)
    }

    pub fn output_valid(&self, listener: MemberLease, tick: u64, revision: u64) -> bool {
        !self.terminal
            && revision == self.revision
            && tick.checked_add(1) == Some(self.tick)
            && self.member_valid(listener)
    }

    fn tick_allowed(&self, tick: u64) -> bool {
        !self.terminal
            && tick
                .checked_sub(self.tick)
                .is_some_and(|delta| delta < QUEUE_SLOTS as u64)
    }

    fn index(&self, lease: MemberLease) -> Option<usize> {
        if self.terminal {
            return None;
        }
        self.members.iter().position(|slot| {
            slot.as_ref().is_some_and(|member| member.lease == lease)
        })
    }

    fn bump(&mut self) -> Option<u64> {
        if self.terminal {
            return None;
        }
        match self.revision.checked_add(1) {
            Some(next) => {
                self.revision = next;
                Some(next)
            }
            None => {
                self.close();
                None
            }
        }
    }

    fn clear_slot(&mut self, index: usize) {
        self.members[index] = None;
        for member in self.members.iter_mut().flatten() {
            member.gains[index] = 1.0;
        }
    }

    fn close(&mut self) {
        self.terminal = true;
        self.members = std::array::from_fn(|_| None);
    }
}

fn valid_opus(payload: &[u8]) -> bool {
    if !(MIN_PACKET_BYTES..=MAX_PACKET_BYTES).contains(&payload.len())
        || !matches!(packet::get_nb_channels(payload), Ok(Channels::Mono))
        || !matches!(packet::get_nb_samples(payload, SAMPLE_RATE), Ok(FRAME_SAMPLES))
    {
        return false;
    }
    // Packet structural parsing is stateless and bounded by MAX_PACKET_BYTES.
    // The total duration is exactly 20 ms; multiple subframes are acceptable
    // only if all are structurally valid and nonempty (no DTX/loss synthesis).
    packet::parse(payload).is_ok_and(|parsed| {
        !parsed.frames.is_empty() && parsed.frames.iter().all(|frame| !frame.is_empty())
    })
}

pub struct LocalMic {
    member: MemberLease,
    selected_source: Option<u64>,
    permit: Option<MicPermit>,
    encoder: Option<Encoder>,
    last_tick: Option<u64>,
    // Never re-use a once-attempted permit even after local codec failure.
    last_enabled_epoch: Option<u64>,
}

impl LocalMic {
    pub fn new(member: MemberLease) -> Self {
        Self {
            member,
            selected_source: None,
            permit: None,
            encoder: None,
            last_tick: None,
            last_enabled_epoch: None,
        }
    }

    /// Trusted local source selection also revokes the room's preceding epoch
    /// and queue; no silent automatic re-enable, even on same-source choice.
    pub fn select_source(
        &mut self,
        room: &mut Room,
        origin: Origin,
        source_id: u64,
    ) -> bool {
        if !room.select_source(origin, self.member, source_id) {
            return false;
        }
        self.clear();
        self.selected_source = Some(source_id);
        true
    }

    /// Explicit local enable consumes current exact room permit and creates
    /// a fresh mono voice encoder. No device or capture operation here.
    pub fn enable(&mut self, room: &mut Room, origin: Origin, permit: MicPermit) -> bool {
        self.enable_with(room, origin, permit, create_voice_encoder)
    }

    // Private constructor seam for deterministic codec failures in this
    // module's tests. The public path can only use the real Opus encoder.
    fn enable_with(
        &mut self,
        room: &mut Room,
        origin: Origin,
        permit: MicPermit,
        create: impl FnOnce() -> Option<Encoder>,
    ) -> bool {
        if origin != Origin::Local
            || permit.lease.member != self.member
            || self.selected_source != Some(permit.source_id)
            || !room.permit_valid(permit)
        {
            return false;
        }
        // Do NOT allow a duplicate click using the same permit to replay the
        // codec's old sequence/timing. Caller must obtain a fresh room epoch.
        if self.last_enabled_epoch.is_some_and(|old| permit.lease.epoch <= old) {
            return false;
        }
        self.clear();
        self.last_enabled_epoch = Some(permit.lease.epoch);
        let Some(encoder) = create() else {
            // Authenticated, exact *fresh* grant was already verified.
            // Failure must take the room's decoder and pending voice down too.
            self.fail_closed(room, permit.lease);
            return false;
        };
        self.encoder = Some(encoder);
        self.permit = Some(permit);
        true
    }

    /// Local synthetic sample fixture only. In this in-process lab a revoked
    /// room permit is checked before accessing the encoder. A future remote
    /// engine needs equivalent local disable plus authenticated epoch revoke.
    pub fn encode(
        &mut self,
        room: &mut Room,
        tick: u64,
        samples: &[i16; FRAME_SAMPLES],
    ) -> Option<TalkPacket> {
        self.encode_with(room, tick, samples, |encoder, input, output| {
            encoder.encode(input, output).ok()
        })
    }

    // Private test seam, not a public alternate encoder or injection API.
    fn encode_with(
        &mut self,
        room: &mut Room,
        tick: u64,
        samples: &[i16; FRAME_SAMPLES],
        encode: impl FnOnce(&mut Encoder, &[i16; FRAME_SAMPLES], &mut [u8; MAX_PACKET_BYTES]) -> Option<usize>,
    ) -> Option<TalkPacket> {
        let permit = self.permit?;
        if !room.permit_valid(permit) {
            self.clear();
            return None;
        }
        if !room.tick_allowed(tick) || self.last_tick.is_some_and(|last| tick <= last) {
            return None;
        }
        let sequence = tick.checked_sub(permit.lease.start_tick)?;
        let mut payload = [0u8; MAX_PACKET_BYTES];
        let result = self.encoder.as_mut().and_then(|encoder| encode(encoder, samples, &mut payload));
        let count = match result {
            Some(count) if (MIN_PACKET_BYTES..=MAX_PACKET_BYTES).contains(&count) => count,
            _ => {
                self.fail_closed(room, permit.lease);
                return None;
            }
        };
        if !valid_opus(&payload[..count]) {
            self.fail_closed(room, permit.lease);
            return None;
        }
        self.last_tick = Some(tick);
        Some(TalkPacket {
            lease: permit.lease,
            sequence,
            tick,
            payload: payload[..count].to_vec(),
        })
    }

    /// Stop/hard mute drops local codec and permit BEFORE contacting the
    /// in-process router. A stale local stop cannot revoke a newer lease.
    pub fn stop(&mut self, room: &mut Room) -> bool {
        let permit = self.permit;
        self.clear();
        permit.is_some_and(|p| room.revoke_mic(Origin::Local, p.lease))
    }

    pub fn hard_mute(&mut self, room: &mut Room) -> bool {
        self.stop(room)
    }

    /// Keep the exact verified lease in hand until revocation is complete.
    /// A later hard_mute is not needed to purge the old room queue.
    fn fail_closed(&mut self, room: &mut Room, lease: MicLease) {
        self.clear();
        let _ = room.revoke_mic(Origin::Local, lease);
    }

    fn clear(&mut self) {
        self.encoder = None;
        self.permit = None;
        self.last_tick = None;
    }
}


fn create_voice_encoder() -> Option<Encoder> {
    let mut encoder = Encoder::new(SAMPLE_RATE, Channels::Mono, Application::Voip).ok()?;
    encoder.set_bitrate(Bitrate::Bits(VOICE_BITRATE)).ok()?;
    encoder.set_vbr(false).ok()?;
    encoder.set_dtx(false).ok()?;
    encoder.set_signal(Signal::Voice).ok()?;
    Some(encoder)
}

#[cfg(test)]
mod fail_closed_codec_tests {
    use super::*;

    fn setup() -> (Room, LocalMic, MemberLease, MemberLease, MicPermit) {
        let mut room = Room::new();
        let speaker = room.join(11).expect("speaker");
        let listener = room.join(22).expect("listener");
        let mut local = LocalMic::new(speaker);
        assert!(local.select_source(&mut room, Origin::Local, 333));
        let permit = room.enable_mic(Origin::Local, speaker).expect("local permit");
        (room, local, speaker, listener, permit)
    }

    fn fixture() -> [i16; FRAME_SAMPLES] {
        std::array::from_fn(|i| ((i as i32 % 71) * 400 - 14_000) as i16)
    }

    fn assert_purged(room: &mut Room, local: &mut LocalMic, permit: MicPermit) {
        assert!(!room.mic_valid(permit.lease));
        assert_eq!(room.queued(permit.lease), 0);
        assert!(local.permit.is_none());
        assert!(local.encoder.is_none());
        assert!(!local.hard_mute(room)); // already revoked; not a deferred purge
        assert!(!local.enable(room, Origin::Local, permit)); // no re-enable on old epoch
        for _ in 0..QUEUE_SLOTS {
            for mix in room.mix_tick() {
                assert_eq!(mix.contributors, 0);
                assert!(mix.samples.iter().all(|sample| *sample == 0));
            }
        }
    }

    #[test]
    fn actual_queued_voice_is_revoked_if_local_encode_fails() {
        let (mut room, mut local, speaker, listener, permit) = setup();
        assert!(local.enable(&mut room, Origin::Local, permit));
        let signal = fixture();
        for tick in 0..3 {
            let talk = local.encode(&mut room, tick, &signal).expect("real Opus");
            assert!(room.ingress(speaker, &talk));
        }
        let mixed = room.mix_tick();
        let pending_output = mixed.iter().find(|mix| mix.listener == listener).expect("listener mix");
        assert_eq!(pending_output.contributors, 1);
        assert!(room.mix_valid(pending_output));
        assert_eq!(room.queued(permit.lease), 2);
        // Current room tick=1, next future tick=3, real queued ticks 1+2.
        assert!(local.encode_with(&mut room, 3, &signal, |_, _, _| None).is_none());
        assert!(!room.mix_valid(pending_output)); // pre-failure output generation invalid
        assert_purged(&mut room, &mut local, permit);
    }

    #[test]
    fn malformed_generated_packet_revokes_real_pending_voice() {
        let (mut room, mut local, speaker, _, permit) = setup();
        assert!(local.enable(&mut room, Origin::Local, permit));
        let signal = fixture();
        let talk = local.encode(&mut room, 0, &signal).expect("real Opus");
        assert!(room.ingress(speaker, &talk));
        assert_eq!(room.queued(permit.lease), 1);
        // Structurally invalid for this mono profile, despite allowed length.
        assert!(local.encode_with(&mut room, 1, &signal, |_, _, out| {
            out[0] = 0x04; // stereo TOC, not a mono talkback packet
            Some(MAX_PACKET_BYTES)
        }).is_none());
        assert_purged(&mut room, &mut local, permit);
    }

    #[test]
    fn fresh_authorized_initialization_failure_purges_room_without_touching_wrong_epoch() {
        let (mut room, mut local, speaker, listener, permit) = setup();
        // Another membership cannot use this mic's fresh grant, and a
        // rejected remote/stale permit must not revoke the legitimate grant.
        let mut wrong_local = LocalMic::new(listener);
        assert!(!wrong_local.enable_with(&mut room, Origin::Local, permit, || panic!("wrong permit used")));
        assert!(!local.enable_with(&mut room, Origin::Remote, permit, || panic!("remote permit used")));
        assert!(room.mic_valid(permit.lease));

        // Feed valid real Opus for the already-authorized fresh epoch via the
        // private fixture before simulating local encoder initialization failure.
        // This verifies that any accepted pending packet is also purged.
        let mut encoder = create_voice_encoder().expect("real test Opus encoder");
        let mut bytes = [0u8; MAX_PACKET_BYTES];
        let count = encoder.encode(&fixture(), &mut bytes).expect("real Opus");
        let talk = TalkPacket {
            lease: permit.lease,
            sequence: 0,
            tick: permit.lease.start_tick,
            payload: bytes[..count].to_vec(),
        };
        assert!(room.ingress(speaker, &talk));
        assert_eq!(room.queued(permit.lease), 1);
        assert!(!local.enable_with(&mut room, Origin::Local, permit, || None));
        assert_purged(&mut room, &mut local, permit);

        let fresh = room.enable_mic(Origin::Local, speaker).expect("fresh room permit");
        assert!(!local.enable_with(&mut room, Origin::Local, permit, || panic!("old epoch used")));
        assert!(room.mic_valid(fresh.lease));
        assert!(local.enable(&mut room, Origin::Local, fresh));
    }
}
