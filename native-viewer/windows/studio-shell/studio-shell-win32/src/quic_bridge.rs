// SPDX-License-Identifier: AGPL-3.0-or-later
//! The only glue between the independent encrypted loopback transport and
//! the existing Win32 viewer's MediaSink. No sockets or codec implementation
//! in the shell; no physical audio, no external host, no mutable DLL ABI.
use std::{path::PathBuf,sync::Arc};
use tailremote_hybrid_pcm_lab::{adapter as a,loopback::{DemoHandle,DemoReport,OwnerPolicy,Prepared}};
use studio_ui_core::transport_boundary::{self as ui,MediaSink as UiSink,SessionSource,SessionKind,TransportConnectionState,TransportAudioIntegrity,TransportDiagnostics,BackpressureOutcome};
pub type MeterFn=Arc<dyn Fn(&[u8])+Send+Sync+ 'static>;
struct BridgeSink{sink:Arc<dyn UiSink>,expected:a::SessionMeta,meter:MeterFn}
fn map(out:BackpressureOutcome)->a::SinkStatus{match out{
 BackpressureOutcome::Accepted=>a::SinkStatus::Accepted,BackpressureOutcome::AcceptedEvictedOldest=>a::SinkStatus::AcceptedEvicted,
 BackpressureOutcome::RejectedQueueFull=>a::SinkStatus::Backpressure,_=>a::SinkStatus::Rejected}}
impl a::MediaSink for BridgeSink{
 fn begin(&mut self,s:&a::SessionMeta)->a::SinkStatus{
  let e=&self.expected;
  if s.generation!=e.generation||s.epoch!=e.epoch||s.sample_rate!=e.sample_rate||s.sample_format!=a::PCM_S16LE||s.channels!=2||s.width!=e.width||s.height!=e.height||s.fps_num!=e.fps_num||
   s.video_codec!=a::H264_ANNEXB||s.music_authorized!=1||s.talkback_authorized!=0||s.requested_room_mode!=e.requested_room_mode||s.allow_fallback!=e.allow_fallback{return a::SinkStatus::Rejected}
  a::SinkStatus::Accepted
 }
 fn audio(&mut self,m:&a::AudioMeta,d:&[u8])->a::SinkStatus{
  if m.generation!=self.expected.generation||m.epoch!=self.expected.epoch||m.sample_rate!=self.expected.sample_rate||m.sample_format!=a::PCM_S16LE||
   m.channels!=2||m.pts_us!=((m.sample_position*1_000_000)/u64::from(m.sample_rate)) as i64||d.len()!=m.frame_count as usize*4{return a::SinkStatus::Rejected}
  (self.meter)(d);
  map(self.sink.submit_audio(ui::PcmAudioChunk{pcm_bytes:d,frame_count:m.frame_count,sample_rate:m.sample_rate,bit_depth:16,pts_us:m.pts_us,sequence:m.sequence,is_discontinuity:m.flags&a::AUDIO_DISCONTINUITY!=0}))
 }
 fn video(&mut self,m:&a::VideoMeta,d:&[u8])->a::SinkStatus{
  // Existing ViewerSubmitter sets DTS = PTS. This negotiated test profile is
  // all-IDR/no-B-frame; refuse other metadata instead of silently reordering.
  if m.generation!=self.expected.generation||m.epoch!=self.expected.epoch||m.pts_us!=m.dts_us||m.width!=self.expected.width||m.height!=self.expected.height||m.codec!=a::H264_ANNEXB{return a::SinkStatus::Rejected}
  map(self.sink.submit_video(ui::EncodedVideoFrame{annexb_data:d,pts_us:m.pts_us,dts_us:m.dts_us,sequence:m.sequence,
   is_keyframe:m.flags&a::VIDEO_KEYFRAME!=0,is_discontinuity:m.flags&a::VIDEO_DISCONTINUITY!=0}))
 }
 fn status(&mut self,m:&a::StatusMeta)->a::SinkStatus{
  if m.generation!=self.expected.generation||m.epoch!=self.expected.epoch||m.requested_room_mode!=self.expected.requested_room_mode{return a::SinkStatus::Rejected}
  a::SinkStatus::Accepted
 }
 fn end(&mut self,s:&a::SessionMeta,_:u32)->a::SinkStatus{
  if s.generation!=self.expected.generation||s.epoch!=self.expected.epoch{return a::SinkStatus::Rejected}
  self.sink.notify_audio_eos();self.sink.notify_video_eos(s.total_video_frames);a::SinkStatus::Accepted
 }
}
pub struct QuicSource{handle:DemoHandle,prepared:Option<Prepared>,meter:MeterFn}
impl QuicSource{
 pub fn launch(path:PathBuf,policy:OwnerPolicy,generation:u64,prior:Option<(u64,u64)>,meter:MeterFn)->Result<Self,String>{
  Ok(Self{handle:DemoHandle::launch(path,policy,generation,prior).map_err(|e|e.to_string())?,prepared:None,meter})
 }
 pub fn try_prepare(&mut self)->Option<Result<Prepared,String>>{
  let event=self.handle.try_ready()?;if let Ok(ref p)=event{self.prepared=Some(p.clone());}Some(event)
 }
 pub fn result(&self)->Option<Result<DemoReport,String>>{self.handle.result()}
 pub fn video_stopped(&self)->bool{self.handle.status().video_stopped}
 pub fn mode_text(&self)->String{
  let x=self.handle.status();
  let req=match x.requested_mode{a::ROOM_HYBRID=>"Hybrid",a::ROOM_PCM=>"PCM",_=>"Negotiating"};
  let playing=match x.actual_mode{a::ACTUAL_PCM=>"PCM".into(),a::ACTUAL_OPUS=>"Opus fallback".into(),a::ACTUAL_PROBE=>format!("PCM probe {}%",x.pcm_level*25),_=>"Waiting".into()};
  let q=match x.last_quality{Some(0)=>"exact",Some(1)=>"FEC exact",Some(2)=>"Opus repair",Some(3)=>"PLC",Some(4)=>"fade",Some(5)=>"muted",_=>"waiting"};
  format!("{req} → {playing} · {q} · concealed {} · {:.1}ms",x.quality_blocks[3]+x.quality_blocks[4]+x.quality_blocks[5],x.rtt_ms)
 }
}
impl SessionSource for QuicSource{
 fn kind(&self)->SessionKind{SessionKind::LocalQuicDemo}
 fn start(&mut self,sink:Arc<dyn UiSink>)->Result<(),String>{
  // Called on UI owner thread only AFTER start_embedded succeeds for the
  // authenticated offer. The worker's GO is gated by this message.
  let p=self.prepared.as_ref().ok_or("no authenticated preflight")?;let expected=p.session;let meter=self.meter.clone();
  self.handle.authorize_ready(Box::new(move |_|Box::new(BridgeSink{sink,expected,meter}))).map_err(|e|e.to_string())
 }
 fn stop(&mut self){self.handle.stop();}
 fn request_keyframe(&self,_:&str){self.handle.request_keyframe();}
 fn diagnostics(&self)->TransportDiagnostics{
  let x=self.handle.status();
  let integrity=match x.last_quality{Some(0)=>Some(TransportAudioIntegrity::PcmExact),Some(1)=>Some(TransportAudioIntegrity::FecRecovered),Some(2)=>Some(TransportAudioIntegrity::OpusRepair),
   Some(3)=>Some(TransportAudioIntegrity::OpusPlc),Some(4)=>Some(TransportAudioIntegrity::Fade),Some(5)=>Some(TransportAudioIntegrity::Muted),_=>None};
  TransportDiagnostics{kind:Some(SessionKind::LocalQuicDemo),connection_state:Some(if self.prepared.is_some(){TransportConnectionState::ConnectedDirect}else{TransportConnectionState::Connecting}),
   rtt_ms:if x.rtt_ms>0.0{Some(x.rtt_ms as f32)}else{None},packet_loss_pct:None,audio_integrity:integrity,peer_count:0,
   note:format!("Encrypted localhost test, synthetic host process. {}",self.mode_text())}
 }
}

