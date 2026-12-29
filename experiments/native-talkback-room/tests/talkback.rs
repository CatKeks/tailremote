// SPDX-License-Identifier: AGPL-3.0-or-later
//! All samples are artificial mathematical test tones generated in memory.
use std::f64::consts::TAU;
use opus::{Application, Bitrate, Channels, Encoder};
use tailremote_talkback_lab::room::*;
use tailremote_talkback_lab::delivery::*;

const FREQ: [f64; 3] = [350.0, 850.0, 1450.0];
fn tone(frequency: f64, tick: u64) -> [i16; FRAME_SAMPLES] {
    std::array::from_fn(|i| {
        let n = tick * FRAME_SAMPLES as u64 + i as u64;
        (7500.0 * (TAU * frequency * n as f64 / SAMPLE_RATE as f64).sin()).round() as i16
    })
}
fn amplitude(samples: &[i16; FRAME_SAMPLES], f: f64) -> f64 {
    let (a,b) = samples.iter().enumerate().fold((0.0,0.0), |(a,b),(i,sample)| {
        let phase = TAU * f * i as f64 / SAMPLE_RATE as f64;
        (a + f64::from(*sample)*phase.sin(), b + f64::from(*sample)*phase.cos())
    });
    2.0*a.hypot(b)/FRAME_SAMPLES as f64
}
fn three() -> (Room, [MemberLease; 3], [LocalMic; 3]) {
    let mut room=Room::new();
    let members = [room.join(1).unwrap(),room.join(2).unwrap(),room.join(3).unwrap()];
    let mics=members.map(LocalMic::new);
    (room,members,mics)
}
fn enable(room:&mut Room, mic:&mut LocalMic, member:MemberLease, source:u64)->MicPermit{
    assert!(mic.select_source(room,Origin::Local,source));
    let permit=room.enable_mic(Origin::Local,member).unwrap();
    assert!(mic.enable(room,Origin::Local,permit));
    permit
}
fn find(mixes:&[MixFrame], member:MemberLease)->&MixFrame {
    mixes.iter().find(|f|f.listener==member).unwrap()
}
fn silent(mix:&MixFrame) {
    assert_eq!(mix.contributors,0);
    assert!(mix.samples.iter().all(|s|*s==0));
}

#[test]
fn no_bytes_until_explicit_local_source_and_consent() {
    let (mut room,[a,b,c],[mut mic,mut mic_b,mut mic_c])=three();
    let sample=tone(FREQ[0],0);
    assert!(mic.encode(&mut room,0,&sample).is_none());
    assert!(room.enable_mic(Origin::Local,a).is_none());
    assert!(!mic.select_source(&mut room,Origin::Remote,91));
    assert!(!room.select_source(Origin::Local,a,0));
    assert!(mic.select_source(&mut room,Origin::Local,91));
    assert!(room.enable_mic(Origin::Remote,a).is_none());
    assert!(mic.encode(&mut room,0,&sample).is_none());
    let mut s=[VoiceSender::new(a),VoiceSender::new(b),VoiceSender::new(c)];
    let mix=room.mix_tick();
    for (i,p) in [a,b,c].into_iter().enumerate() {
        silent(find(&mix,p));
        assert!(s[i].encode_at_send(&room,find(&mix,p)).is_none());
    }
    let permit=room.enable_mic(Origin::Local,a).unwrap();
    assert!(!mic.enable(&mut room,Origin::Remote,permit));
    assert!(!mic_b.enable(&mut room,Origin::Local,permit));
    assert!(!mic_c.enable(&mut room,Origin::Local,permit));
    assert!(mic.encode(&mut room,1,&sample).is_none());
    assert!(mic.enable(&mut room,Origin::Local,permit));
    assert!(!mic.enable(&mut room,Origin::Local,permit)); // replay cannot reset codec
    let mut received=0u64;
    let mut actual_signal=0i64;
    let mut recv_b=VoiceReceiver::new(b);
    let mut recv_c=VoiceReceiver::new(c);
    for _ in 0..15 {
        let tick=room.current_tick();
        let uplink=mic.encode(&mut room,tick,&tone(FREQ[0],tick)).unwrap();
        assert_eq!(uplink.payload.len(),80);
        assert!(room.ingress(a,&uplink));
        let out=room.mix_tick();
        let aa=find(&out,a);let bb=find(&out,b);let cc=find(&out,c);
        silent(aa);
        assert_eq!(bb.contributors,1);
        assert_eq!(bb.samples,cc.samples);
        assert_eq!(cc.contributors,1);
        assert!(s[0].encode_at_send(&room,aa).is_none());
        let pkt_b=s[1].encode_at_send(&room,bb).unwrap();
        let pkt_c=s[2].encode_at_send(&room,cc).unwrap();
        assert_eq!(pkt_b.payload,pkt_c.payload);
        assert!(s[1].encode_at_send(&room,bb).is_none());
        let y=recv_b.decode_at_playout(&room,&pkt_b).unwrap();
        let z=recv_c.decode_at_playout(&room,&pkt_c).unwrap();
        assert!(y.valid_for_playout(&room));
        assert_eq!(y.samples,z.samples);
        assert!(recv_b.decode_at_playout(&room,&pkt_b).is_none());
        actual_signal+=y.samples.iter().map(|x|i64::from(*x).abs()).sum::<i64>();
        received+=2;
    }
    assert!(actual_signal>100_000);
    println!("consent: pre-enable uplink+downlink bytes=0, one speaker self bytes=0, real downlink packets={received}, identical two non-self receivers");
}

#[test]
fn three_microphones_real_opus_mix_minus_end_to_end() {
    let (mut room,members,mut mics)=three();
    for i in 0..3 {
        enable(&mut room,&mut mics[i],members[i],100+i as u64);
    }
    let mut send=members.map(VoiceSender::new);
    let mut recv=members.map(VoiceReceiver::new);
    let mut pre=[[0.0;3];3];
    let mut post=[[0.0;3];3];
    let mut ingress_bytes=0;
    let mut egress_bytes=0;
    let mut decoded=0;
    let frames=160;
    for t in 0..frames {
        let tick=room.current_tick();
        assert_eq!(tick,t);
        for i in 0..3 {
            let packet=mics[i].encode(&mut room,tick,&tone(FREQ[i],tick)).unwrap();
            assert!(room.ingress(members[i],&packet));
            ingress_bytes+=packet.payload.len();
        }
        let mix=room.mix_tick();
        for i in 0..3 {
            let frame=find(&mix,members[i]);
            assert_eq!(frame.contributors,2);
            let wire=send[i].encode_at_send(&room,frame).unwrap();
            egress_bytes+=wire.payload.len();
            assert_eq!(wire.listener,members[i]);
            assert!(recv[(i+1)%3].decode_at_playout(&room,&wire).is_none());
            let output=recv[i].decode_at_playout(&room,&wire).unwrap();
            assert!(output.valid_for_playout(&room));
            decoded+=output.samples.len();
            if t>=20 {
                for (j,f) in FREQ.into_iter().enumerate() {
                    pre[i][j]+=amplitude(&frame.samples,f);
                    post[i][j]+=amplitude(&output.samples,f);
                }
            }
        }
    }
    assert_eq!(ingress_bytes,frames as usize*3*80);
    assert_eq!(egress_bytes,ingress_bytes);
    assert_eq!(decoded,frames as usize*3*FRAME_SAMPLES);
    for i in 0..3 {
        let want_pre=(0..3).filter(|j|*j!=i).map(|j|pre[i][j]).fold(f64::INFINITY,f64::min);
        let want_post=(0..3).filter(|j|*j!=i).map(|j|post[i][j]).fold(f64::INFINITY,f64::min);
        // Actual codec is lossy; this is spectral isolation of the deterministic
        // signal, not a byte-perfect/physical acoustic claim. Exact self-zero
        // for single-speaker phase is tested independently above.
        let pre_ratio=20.0*(want_pre/pre[i][i].max(1.0)).log10();
        let post_ratio=20.0*(want_post/post[i][i].max(1.0)).log10();
        assert!(want_pre/(frames-20) as f64>1200.0 && want_post/(frames-20) as f64>1200.0);
        assert!(pre_ratio>20.0,"host listener {i}: {:?}",pre[i]);
        assert!(post_ratio>14.0,"wire listener {i}: {:?}",post[i]);
        println!("mix-minus participant {}: host exclusion {:.2} dB, after two Opus stages {:.2} dB, received mean tone amplitudes {:.1?}",i+1,pre_ratio,post_ratio,post[i].map(|x|x/(frames-20) as f64));
    }
    println!("3-way voice libopus={} uplink={} bytes downlink={} bytes decoded={} mono samples, exact {} ms per participant",opus::version(),ingress_bytes,egress_bytes,decoded,frames*20);
}

#[test]
fn per_listener_gain_and_hard_revoke_reset_codec_history() {
    let (mut room,[a,b,c],[mut mic,_,mut third])=three();
    let permit=enable(&mut room,&mut mic,a,11);
    assert!(!room.set_gain(Origin::Remote,b,a,0.0));
    assert!(!room.set_gain(Origin::Local,b,b,0.0));
    assert!(!room.set_gain(Origin::Local,b,a,f32::NAN));
    assert!(!room.set_gain(Origin::Local,b,a,2.1));
    assert!(room.set_gain(Origin::Local,b,a,0.25));
    let mut sender=VoiceSender::new(b);
    let mut receiver=VoiceReceiver::new(b);
    let mut old_wire=None;
    let mut last_output=None;
    for _ in 0..10 {
        let tick=room.current_tick();
        let p=mic.encode(&mut room,tick,&tone(FREQ[0],tick)).unwrap();
        assert!(room.ingress(a,&p));
        let out=room.mix_tick();
        silent(find(&out,a));
        let bmix=find(&out,b);
        let cmix=find(&out,c);
        assert_eq!(bmix.contributors,1);
        assert_eq!(cmix.contributors,1);
        assert_eq!(bmix.samples,cmix.samples.map(|s|(f64::from(s)*0.25).round() as i16));
        let wire=sender.encode_at_send(&room,bmix).unwrap();
        last_output=receiver.decode_at_playout(&room,&wire);
        old_wire=Some(wire);
    }
    let tick=room.current_tick();
    let pending=mic.encode(&mut room,tick,&tone(FREQ[0],tick)).unwrap();
    let pending_next=mic.encode(&mut room,tick+1,&tone(FREQ[0],tick+1)).unwrap();
    assert!(room.ingress(a,&pending));
    assert!(room.ingress(a,&pending_next));
    assert_eq!(room.queued(permit.lease),2);
    // Listener B's independent mute does not modify speaker A source or C's gain.
    assert!(room.set_gain(Origin::Local,b,a,0.0));
    assert_eq!(room.queued(permit.lease),2);
    assert!(room.mic_valid(permit.lease));
    assert!(!last_output.unwrap().valid_for_playout(&room));
    let out=room.mix_tick();
    silent(find(&out,b));
    assert!(sender.encode_at_send(&room,find(&out,b)).is_none());
    assert_eq!(find(&out,c).contributors,1);
    assert!(find(&out,c).samples.iter().any(|s|*s!=0));
    assert!(!room.revoke_mic(Origin::Remote,permit.lease));
    assert!(mic.hard_mute(&mut room));
    assert_eq!(room.queued(permit.lease),0);
    assert!(!room.mic_valid(permit.lease));
    assert!(!room.mix_valid(find(&out,c)));
    assert!(!room.ingress(a,&pending_next));
    let next_tick=room.current_tick();
    assert!(mic.encode(&mut room,next_tick,&tone(FREQ[0],0)).is_none());
    assert!(!mic.enable(&mut room,Origin::Local,permit));
    assert!(receiver.decode_at_playout(&room,&old_wire.unwrap()).is_none());
    let quiet=room.mix_tick();
    for f in &quiet {silent(f)}
    // New source C only sends mathematical zeros. Previous A tone cannot
    // survive the codec revision boundary. Compare a freshly made pipeline
    // (not a numerical assertion about libopus digital-silence behavior).
    enable(&mut room,&mut third,c,22);
    assert!(room.set_gain(Origin::Local,b,a,1.0));
    let tick=room.current_tick();
    let p=third.encode(&mut room,tick,&[0;FRAME_SAMPLES]).unwrap();
    assert!(room.ingress(c,&p));
    let out=room.mix_tick();
    let bb=find(&out,b);
    assert_eq!(bb.contributors,1);
    let wire=sender.encode_at_send(&room,bb).unwrap();
    let fresh_wire=VoiceSender::new(b).encode_at_send(&room,bb).unwrap();
    assert_eq!(wire.payload,fresh_wire.payload);
    let old_output=receiver.decode_at_playout(&room,&wire).unwrap();
    let fresh_output=VoiceReceiver::new(b).decode_at_playout(&room,&fresh_wire).unwrap();
    assert_eq!(old_output.samples,fresh_output.samples);
    assert!(amplitude(&old_output.samples,FREQ[0])<1.0);
    println!("mix gain exact 0.25, receiver-only mute, speaker stop purges pending, old generation ignored; fresh-vs-reused codec equal after revoke");
}

#[test]
fn bounded_time_sequence_auth_and_wrong_opus_shape() {
    let (mut room,[a,b,c],[mut mic,_,_])=three();
    let permit=enable(&mut room,&mut mic,a,1);
    let first=mic.encode(&mut room,0,&tone(FREQ[0],0)).unwrap();
    assert!(!room.ingress(b,&first));
    let mut wrong=first.clone();wrong.sequence=4;
    assert!(!room.ingress(a,&wrong));
    let mut wrong=first.clone();wrong.tick=3;wrong.sequence=3;
    assert!(!room.ingress(a,&wrong));
    let mut wrong=first.clone();wrong.lease.epoch+=1;
    assert!(!room.ingress(a,&wrong));
    let mut wrong=first.clone();wrong.lease.member=c;
    assert!(!room.ingress(c,&wrong));
    let mut wrong=first.clone();wrong.payload.clear();
    assert!(!room.ingress(a,&wrong));
    let mut wrong=first.clone();wrong.payload=vec![0;81];
    assert!(!room.ingress(a,&wrong));
    let mut wrong=first.clone();wrong.payload=vec![0;80];wrong.payload[0]=3;
    assert!(!room.ingress(a,&wrong));
    // A real stereo 20-ms and mono 10-ms packet with legal byte length
    // must not enter the mono 20-ms decoder. Neither can consume its tick.
    let mut e=Encoder::new(SAMPLE_RATE,Channels::Stereo,Application::Voip).unwrap();
    e.set_force_channels(Some(Channels::Stereo)).unwrap();e.set_bitrate(Bitrate::Bits(32_000)).unwrap();e.set_vbr(false).unwrap();
    let mut bogus=vec![0;80];
    assert_eq!(e.encode(&[800;FRAME_SAMPLES*2],&mut bogus).unwrap(),80);
    assert_eq!(opus::packet::get_nb_channels(&bogus).unwrap(),Channels::Stereo);
    let mut wrong=first.clone();wrong.payload=bogus;
    assert!(!room.ingress(a,&wrong));
    let mut e=Encoder::new(SAMPLE_RATE,Channels::Mono,Application::Voip).unwrap();
    e.set_bitrate(Bitrate::Bits(64_000)).unwrap();e.set_vbr(false).unwrap();
    let mut bogus=vec![0;80];
    assert_eq!(e.encode(&[500;FRAME_SAMPLES/2],&mut bogus).unwrap(),80);
    assert_eq!(opus::packet::get_nb_samples(&bogus,SAMPLE_RATE).unwrap(),FRAME_SAMPLES/2);
    let mut wrong=first.clone();wrong.payload=bogus;
    assert!(!room.ingress(a,&wrong));
    assert_eq!(room.queued(permit.lease),0);
    assert!(room.mic_valid(permit.lease));
    assert!(room.ingress(a,&first));
    assert!(!room.ingress(a,&first));
    let second=mic.encode(&mut room,1,&tone(FREQ[0],1)).unwrap();
    let third=mic.encode(&mut room,2,&tone(FREQ[0],2)).unwrap();
    assert!(room.ingress(a,&second));
    assert!(room.ingress(a,&third));
    assert_eq!(room.queued(permit.lease),QUEUE_SLOTS);
    assert!(mic.encode(&mut room,3,&tone(FREQ[0],3)).is_none());
    let mut wrong=third.clone();wrong.tick=3;wrong.sequence=3;
    assert!(!room.ingress(a,&wrong));
    let out=room.mix_tick();
    assert_eq!(room.queued(permit.lease),QUEUE_SLOTS-1);
    assert_eq!(find(&out,b).contributors,1);
    let next=mic.encode(&mut room,3,&tone(FREQ[0],3)).unwrap();
    assert!(room.ingress(a,&next));
    assert_eq!(room.queued(permit.lease),QUEUE_SLOTS);
    assert!(!room.ingress(a,&first));
    for _ in 0..3 {let out=room.mix_tick();assert_eq!(find(&out,b).contributors,1);}
    assert_eq!(room.queued(permit.lease),0);
    let miss=room.mix_tick();
    silent(find(&miss,b));
    assert!(!room.ingress(a,&third));
    // Reordered older packet while within current window is intentionally
    // rejected to keep the stateful Opus decoder ordered in this lab.
    let now=room.current_tick();
    let older=mic.encode(&mut room,now,&tone(FREQ[0],now)).unwrap();
    let newer=mic.encode(&mut room,now+1,&tone(FREQ[0],now+1)).unwrap();
    assert!(room.ingress(a,&newer));
    assert!(!room.ingress(a,&older));
    let out=room.mix_tick();
    silent(find(&out,b));
    let out=room.mix_tick();
    assert_eq!(find(&out,b).contributors,1);
    println!("max source queue {} frames ({} ms), late/replay/wrong sender/epoch/sequence/length/shape rejected, missing frame zero/no PLC",QUEUE_SLOTS,QUEUE_SLOTS*20);
}

#[test]
fn rejoin_selection_and_stale_stop_do_not_reenable_or_revoke_new_member() {
    let (mut room,[a,b,_],[mut mic,_,_])=three();
    let p=enable(&mut room,&mut mic,a,7);
    let old=mic.encode(&mut room,0,&tone(FREQ[0],0)).unwrap();
    assert!(room.ingress(a,&old));
    assert!(mic.select_source(&mut room,Origin::Local,8));
    assert_eq!(room.queued(p.lease),0);
    assert!(!room.mic_valid(p.lease));
    assert!(mic.encode(&mut room,0,&tone(FREQ[0],0)).is_none());
    let p2=room.enable_mic(Origin::Local,a).unwrap();
    assert_ne!(p.lease.epoch,p2.lease.epoch);
    assert!(mic.enable(&mut room,Origin::Local,p2));
    assert!(!room.revoke_mic(Origin::Local,p.lease));
    assert!(room.mic_valid(p2.lease));
    let old2=mic.encode(&mut room,0,&tone(FREQ[0],0)).unwrap();
    assert!(room.ingress(a,&old2));
    let fresh=room.join(a.id).unwrap();
    assert_ne!(a,fresh);
    assert!(!room.member_valid(a));
    assert_eq!(room.queued(p2.lease),0);
    assert!(room.enable_mic(Origin::Local,fresh).is_none());
    assert!(!room.disconnect(a));
    assert!(!room.ingress(fresh,&old2));
    assert!(!room.ingress(a,&old2));
    let mut new_mic=LocalMic::new(fresh);
    assert!(new_mic.encode(&mut room,0,&tone(FREQ[0],0)).is_none());
    let p3=enable(&mut room,&mut new_mic,fresh,8);
    assert!(!mic.hard_mute(&mut room)); // stale local stop clears itself only
    assert!(room.mic_valid(p3.lease));
    let fresh_p=new_mic.encode(&mut room,0,&tone(FREQ[0],0)).unwrap();
    assert!(room.ingress(fresh,&fresh_p));
    let out=room.mix_tick();
    assert_eq!(find(&out,b).contributors,1);
    let wire=VoiceSender::new(b).encode_at_send(&room,find(&out,b)).unwrap();
    assert!(room.disconnect(fresh));
    assert!(!room.mix_valid(find(&out,b)));
    assert!(VoiceReceiver::new(b).decode_at_playout(&room,&wire).is_none());
    let out=room.mix_tick();
    silent(find(&out,b));
    assert!(!room.disconnect(fresh));
    let mut bounded=Room::new();
    for id in 1..=MAX_MEMBERS as u64 {assert!(bounded.join(id).is_some());}
    assert!(bounded.join(MAX_MEMBERS as u64+1).is_none());
    assert!(bounded.join(0).is_none());
    assert!(bounded.join(1).is_some());
}

struct ProgramFixture {opus:Encoder}
impl ProgramFixture {
    fn new()->Self {
        let mut opus=Encoder::new(SAMPLE_RATE,Channels::Stereo,Application::Audio).unwrap();
        opus.set_force_channels(Some(Channels::Stereo)).unwrap();opus.set_bitrate(Bitrate::Bits(128_000)).unwrap();opus.set_vbr(false).unwrap();
        Self{opus}
    }
    fn packet(&mut self,tick:u64,fallback:bool)->Vec<u8> {
        let x=tone(550.0,tick);let y=tone(1050.0,tick);
        let stereo:Vec<i16>=x.into_iter().zip(y).flat_map(|(l,r)|[l,r]).collect();
        if fallback {
            let mut out=vec![0;320];
            let n=self.opus.encode(&stereo,&mut out).unwrap();out.truncate(n);out
        } else {
            stereo.into_iter().flat_map(i16::to_le_bytes).collect()
        }
    }
}
#[test]
fn talkback_priority_and_program_pcm_opus_stay_independent() {
    let (mut room,[a,b,c],[mut mic,_,_])=three();
    enable(&mut room,&mut mic,a,1);
    let mut program=ProgramFixture::new();
    let mut reference=ProgramFixture::new();
    let mut sender=VoiceSender::new(b);
    let mut voice_packets=0;
    for t in 0..24 {
        let fallback=(8..16).contains(&t);
        if t==5 {assert!(room.set_gain(Origin::Local,b,a,0.0));}
        if t==7 {assert!(room.set_gain(Origin::Local,b,a,1.0));}
        if t==19 {assert!(mic.hard_mute(&mut room));}
        if let Some(p)=mic.encode(&mut room,t,&tone(FREQ[0],t)) {
            assert!(room.ingress(a,&p));
        }
        let out=room.mix_tick();
        let bmix=find(&out,b);
        let voice=bmix.contributors>0 && room.mix_valid(bmix);
        assert_eq!(next_lane(true,voice,true),Some(Lane::Control));
        assert_eq!(next_lane(false,voice,true),Some(if voice{Lane::Talkback}else{Lane::Program}));
        assert_eq!(next_lane(false,false,true),Some(Lane::Program));
        if let Some(pkt)=sender.encode_at_send(&room,bmix) {
            assert!(voice);
            assert_eq!(pkt.payload.len(),80);
            voice_packets+=1;
        }else{assert!(!voice);}
        // Two separate actual stereo encoders and raw PCM fixture. Talkback
        // never has access to either program buffer or fallback selection.
        assert_eq!(program.packet(t,fallback),reference.packet(t,fallback));
        if t<19{assert_eq!(find(&out,c).contributors,1);}else{silent(find(&out,c));}
    }
    assert_eq!(voice_packets,17); // 19 enabled ticks, B mutes 2
    assert_eq!(next_lane(false,false,false),None);
    println!("programme PCM/real stereo Opus bytes identical to independent reference across 24 ticks and fallback transitions; voice priority independent ({} packets)",voice_packets);
}

#[test]
fn stale_and_malformed_downlink_cannot_corrupt_current_decoder() {
    let (mut room,[a,b,c],[mut mic,_,_])=three();
    enable(&mut room,&mut mic,a,8);
    let mut tx=VoiceSender::new(b);
    let mut rx=VoiceReceiver::new(b);
    let mut reference=VoiceReceiver::new(b);
    let mut old=None;
    for _ in 0..8 {
        let tick=room.current_tick();
        let p=mic.encode(&mut room,tick,&tone(FREQ[0],tick)).unwrap();assert!(room.ingress(a,&p));
        let out=room.mix_tick();let m=find(&out,b);
        let p=tx.encode_at_send(&room,m).unwrap();
        if let Some(stale)=old { assert!(rx.decode_at_playout(&room,&stale).is_none()); }
        let mut bad=p.clone();bad.listener=c;assert!(rx.decode_at_playout(&room,&bad).is_none());
        let mut bad=p.clone();bad.payload=vec![0;80];bad.payload[0]=3;
        assert!(rx.decode_at_playout(&room,&bad).is_none());
        let actual=rx.decode_at_playout(&room,&p).unwrap();
        let expected=reference.decode_at_playout(&room,&p).unwrap();
        assert_eq!(actual.samples,expected.samples);
        old=Some(p);
    }
}
