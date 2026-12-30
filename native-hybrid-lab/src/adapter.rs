// SPDX-License-Identifier: AGPL-3.0-or-later
//! Native, non-RT transport-to-viewer adapter. This is not a second viewer,
//! decoder or Win32 UI. One worker dispatches bounded owned copies; external
//! Rust UI or C callback bridge can synchronously hand them to TRV v1.0.
use serde::Serialize;
use std::{collections::VecDeque,ffi::c_void,mem::size_of,sync::{Arc,Condvar,Mutex},thread::{self,JoinHandle},time::Instant};

pub const ABI_VERSION:u32=0x0001_0000;
pub const PCM_S16LE:u16=1;
pub const H264_ANNEXB:u32=1;
pub const AUDIO_DISCONTINUITY:u32=1;
pub const VIDEO_KEYFRAME:u32=1;
pub const VIDEO_DISCONTINUITY:u32=2;
pub const ROOM_PCM:u32=1;
pub const ROOM_OPUS:u32=2;
pub const ROOM_HYBRID:u32=3;
pub const ACTUAL_PCM:u32=1;
pub const ACTUAL_OPUS:u32=2;
pub const ACTUAL_PROBE:u32=3;
pub const REASON_POLICY:u32=1;
pub const REASON_CONGESTION:u32=2;
pub const REASON_PROBE:u32=3;
pub const REASON_RECOVERED:u32=4;
const AUDIO_CAP:usize=16;
const VIDEO_CAP:usize=4;
const MAX_AU:usize=64*1024;
/// Count and freshness bound. Existing comparator uses default; this
/// integration's localhost catch-up configuration has explicit age expiry.
#[derive(Clone,Copy)]
pub struct DispatchLimits{audio_cap:usize,video_cap:usize,max_age:Option<std::time::Duration>}
impl DispatchLimits{
 pub fn localhost_catchup()->Self{Self{audio_cap:48,video_cap:4,max_age:Some(std::time::Duration::from_millis(40))}}
}
impl Default for DispatchLimits{fn default()->Self{Self{audio_cap:AUDIO_CAP,video_cap:VIDEO_CAP,max_age:None}}}

#[repr(u32)]
#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize)]
pub enum Quality{Direct=0,FecExact=1,DecodedOpus=2,OpusPlc=3,Fade=4,Muted=5}
#[repr(C)]
#[derive(Clone,Copy,Debug,Serialize)]
pub struct SessionMeta{
 pub struct_size:u32,pub abi_version:u32,pub generation:u64,pub epoch:u64,
 pub sample_rate:u32,pub channels:u16,pub sample_format:u16,
 pub video_codec:u32,pub width:u32,pub height:u32,pub fps_num:u32,pub fps_den:u32,
 pub requested_room_mode:u32,pub initial_actual_mode:u32,pub initial_reason:u32,pub allow_fallback:u32,
 pub music_authorized:u32,pub talkback_authorized:u32,
 pub total_audio_frames:u64,pub total_video_frames:u64,
}
impl SessionMeta{
 pub fn new(generation:u64,epoch:u64,rate:u32,width:u32,height:u32,fps:u32,audio_frames:u64,video_frames:u64)->Self{
  Self{struct_size:size_of::<Self>() as u32,abi_version:ABI_VERSION,generation,epoch,sample_rate:rate,channels:2,sample_format:PCM_S16LE,
   video_codec:H264_ANNEXB,width,height,fps_num:fps,fps_den:1,requested_room_mode:ROOM_PCM,initial_actual_mode:ACTUAL_PCM,initial_reason:REASON_POLICY,allow_fallback:0,music_authorized:1,talkback_authorized:0,total_audio_frames:audio_frames,total_video_frames:video_frames}
 }
 pub fn with_room(mut self,mode:u32,allow:bool)->Self{self.requested_room_mode=mode;self.allow_fallback=if allow{1}else{0};self}
 fn valid(&self)->bool{self.struct_size==size_of::<Self>() as u32&&self.abi_version==ABI_VERSION&&self.generation>0&&[44100,48000].contains(&self.sample_rate)&&
  self.channels==2&&self.sample_format==PCM_S16LE&&self.video_codec==H264_ANNEXB&&self.width>=16&&self.width<=4096&&self.height>=16&&self.height<=2160&&
  [ROOM_PCM,ROOM_HYBRID].contains(&self.requested_room_mode)&&self.initial_actual_mode==ACTUAL_PCM&&self.initial_reason==REASON_POLICY&&
  self.allow_fallback<=1&&(self.requested_room_mode==ROOM_HYBRID||self.allow_fallback==0)&&self.music_authorized==1&&self.talkback_authorized==0&&self.fps_num>0&&self.fps_num<=240&&self.fps_den>0&&self.fps_den<=1000&&self.total_audio_frames>0&&self.total_audio_frames<=20*48000&&self.total_video_frames>0&&self.total_video_frames<=20*240}
}
#[repr(C)]
#[derive(Clone,Copy,Debug,Serialize)]
pub struct AudioMeta{
 pub struct_size:u32,pub flags:u32,pub generation:u64,pub epoch:u64,pub sequence:u64,pub sample_position:u64,
 pub pts_us:i64,pub capture_mono_us:u64,pub frame_count:u32,pub sample_rate:u32,pub channels:u16,pub sample_format:u16,pub quality:u32,
}
impl AudioMeta{
 pub fn new(s:SessionMeta,seq:u64,pos:u64,frames:u32,capture:u64,quality:Quality)->Self{
  Self{struct_size:size_of::<Self>() as u32,flags:0,generation:s.generation,epoch:s.epoch,sequence:seq,sample_position:pos,
   pts_us:(pos.saturating_mul(1_000_000)/u64::from(s.sample_rate.max(1))) as i64,capture_mono_us:capture,
   frame_count:frames,sample_rate:s.sample_rate,channels:s.channels,sample_format:s.sample_format,quality:quality as u32}
 }
}
#[repr(C)]
#[derive(Clone,Copy,Debug,Serialize)]
pub struct VideoMeta{
 pub struct_size:u32,pub flags:u32,pub generation:u64,pub epoch:u64,pub sequence:u64,
 pub pts_us:i64,pub dts_us:i64,pub capture_mono_us:u64,pub width:u32,pub height:u32,pub codec:u32,pub reserved:u32,
}
impl VideoMeta{
 pub fn new(s:SessionMeta,seq:u64,capture:u64,keyframe:bool,discontinuity:bool)->Self{
  let pts=(seq.saturating_mul(1_000_000).saturating_mul(u64::from(s.fps_den))/u64::from(s.fps_num.max(1))) as i64;
  Self{struct_size:size_of::<Self>() as u32,flags:(if keyframe{VIDEO_KEYFRAME}else{0})|(if discontinuity{VIDEO_DISCONTINUITY}else{0}),
   generation:s.generation,epoch:s.epoch,sequence:seq,pts_us:pts,dts_us:pts,capture_mono_us:capture,width:s.width,height:s.height,codec:s.video_codec,reserved:0}
 }
}
#[repr(C)]
#[derive(Clone,Copy,Debug,Serialize)]
pub struct StatusMeta{pub struct_size:u32,pub requested_room_mode:u32,pub actual_mode:u32,pub reason:u32,pub pcm_level:u32,pub reserved:u32,pub generation:u64,pub epoch:u64}
impl StatusMeta{
 pub fn new(s:SessionMeta,actual_mode:u32,reason:u32,pcm_level:u32)->Self{
  Self{struct_size:size_of::<Self>() as u32,requested_room_mode:s.requested_room_mode,actual_mode,reason,pcm_level,reserved:0,generation:s.generation,epoch:s.epoch}
 }
 pub(crate) fn valid(&self,s:SessionMeta)->bool{
  self.struct_size==size_of::<Self>() as u32&&self.requested_room_mode==s.requested_room_mode&&self.reserved==0&&
  match self.actual_mode{
   ACTUAL_PCM=>self.pcm_level==4&&[REASON_POLICY,REASON_RECOVERED].contains(&self.reason),
   ACTUAL_OPUS=>s.allow_fallback==1&&self.pcm_level==0&&self.reason==REASON_CONGESTION,
   ACTUAL_PROBE=>s.allow_fallback==1&&(1..=4).contains(&self.pcm_level)&&self.reason==REASON_PROBE,
   _=>false,
  }
 }
}
#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize)]
pub enum SinkStatus{Accepted,AcceptedEvicted,Backpressure,Rejected}
impl SinkStatus{
 pub fn from_code(v:i32)->Self{match v{0=>Self::Accepted,1=>Self::AcceptedEvicted,-4=>Self::Backpressure,_=>Self::Rejected}}
 pub fn code(self)->i32{match self{Self::Accepted=>0,Self::AcceptedEvicted=>1,Self::Backpressure=>-4,Self::Rejected=>-1}}
}
#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize)]
pub enum PushResult{Accepted,Full,Invalid,Stale,Closed}
pub trait MediaSink{
 fn begin(&mut self,session:&SessionMeta)->SinkStatus;
 fn audio(&mut self,meta:&AudioMeta,data:&[u8])->SinkStatus;
 fn video(&mut self,meta:&VideoMeta,data:&[u8])->SinkStatus;
 fn status(&mut self,_:&StatusMeta)->SinkStatus{SinkStatus::Accepted}
 fn end(&mut self,session:&SessionMeta,reason:u32)->SinkStatus;
}
#[repr(C)]
#[derive(Clone,Copy)]
pub struct CallbacksV1{
 pub struct_size:u32,pub abi_version:u32,pub user_data:*mut c_void,
 pub begin:Option<unsafe extern "C" fn(*mut c_void,*const SessionMeta)->i32>,
 pub audio:Option<unsafe extern "C" fn(*mut c_void,*const AudioMeta,*const u8,usize)->i32>,
 pub video:Option<unsafe extern "C" fn(*mut c_void,*const VideoMeta,*const u8,usize)->i32>,
 pub status:Option<unsafe extern "C" fn(*mut c_void,*const StatusMeta)->i32>,
 pub end:Option<unsafe extern "C" fn(*mut c_void,*const SessionMeta,u32)->i32>,
}
/// The table and user-data lifetime must be owned by the caller/worker until
/// the dispatch thread has joined. No callback may unwind or block on that
/// worker; bytes/metadata valid only during the call. C code copies before
/// returning (exactly the existing TRV input ownership convention).
pub struct CallbackSink{table:CallbacksV1}
impl CallbackSink{
 pub unsafe fn new(table:CallbacksV1)->Result<Self,&'static str>{
  if table.struct_size!=size_of::<CallbacksV1>() as u32||table.abi_version!=ABI_VERSION||
    table.begin.is_none()||table.audio.is_none()||table.video.is_none()||table.end.is_none(){return Err("invalid callback table")}
  Ok(Self{table})
 }
}
impl MediaSink for CallbackSink{
 fn begin(&mut self,m:&SessionMeta)->SinkStatus{SinkStatus::from_code(unsafe{(self.table.begin.unwrap())(self.table.user_data,m)})}
 fn audio(&mut self,m:&AudioMeta,d:&[u8])->SinkStatus{SinkStatus::from_code(unsafe{(self.table.audio.unwrap())(self.table.user_data,m,d.as_ptr(),d.len())})}
 fn video(&mut self,m:&VideoMeta,d:&[u8])->SinkStatus{SinkStatus::from_code(unsafe{(self.table.video.unwrap())(self.table.user_data,m,d.as_ptr(),d.len())})}
 fn status(&mut self,m:&StatusMeta)->SinkStatus{self.table.status.map_or(SinkStatus::Accepted,|cb|SinkStatus::from_code(unsafe{cb(self.table.user_data,m)}))}
 fn end(&mut self,m:&SessionMeta,r:u32)->SinkStatus{SinkStatus::from_code(unsafe{(self.table.end.unwrap())(self.table.user_data,m,r)})}
}
#[no_mangle]pub extern "C" fn trta_adapter_abi_version()->u32{ABI_VERSION}
#[no_mangle]pub extern "C" fn trta_session_meta_size()->usize{size_of::<SessionMeta>()}
#[no_mangle]pub extern "C" fn trta_audio_meta_size()->usize{size_of::<AudioMeta>()}
#[no_mangle]pub extern "C" fn trta_video_meta_size()->usize{size_of::<VideoMeta>()}
#[no_mangle]pub extern "C" fn trta_status_meta_size()->usize{size_of::<StatusMeta>()}
#[no_mangle]pub extern "C" fn trta_callbacks_size()->usize{size_of::<CallbacksV1>()}
#[derive(Clone,Debug,Default,Serialize)]
pub struct DispatchStats{
 pub status_accepted:u64,pub status_rejected:u64,pub status_replaced:u64,
 pub began:u64,pub ended:u64,pub begin_errors:u64,pub end_errors:u64,
 pub queued_audio:u64,pub queued_video:u64,pub queue_dropped_audio:u64,pub queue_dropped_video:u64,
 pub stale_queue_audio:u64,pub stale_queue_video:u64,
 pub peak_audio:usize,pub peak_video:usize,pub accepted_audio:u64,pub accepted_video:u64,
 pub sink_rejected_audio:u64,pub sink_rejected_video:u64,pub sink_evicted_audio:u64,pub sink_evicted_video:u64,
 pub invalid_metadata:u64,pub sequence_errors:u64,pub stale_rejected:u64,pub closed_rejected:u64,
 pub audio_frames_accepted:u64,pub quality_accepted:[u64;6],pub video_gap_frames:u64,
 pub max_callback_us:u128,pub audio_discontinuities:u64,pub video_discontinuities:u64,
 pub video_stop_signals:u64,pub revoked_video_rejected:u64,pub revoked_video_queued:u64,
}
struct State{
 meta:SessionMeta,stats:DispatchStats,limits:DispatchLimits,audio:VecDeque<(AudioMeta,Vec<u8>,Instant)>,video:VecDeque<(VideoMeta,Vec<u8>,Instant)>,
 status:Option<StatusMeta>,
 next_audio:u64,next_pos:u64,next_video:u64,last_audio_capture:u64,last_video_capture:u64,
 audio_gap:bool,video_gap:bool,video_closed:bool,closing:bool,reason:u32,
}
struct Shared{state:Mutex<State>,changed:Condvar,video_gate:Mutex<()>}
#[derive(Clone)]
pub struct Handle{shared:Arc<Shared>}
impl Handle{
 pub fn meta(&self)->SessionMeta{self.shared.state.lock().unwrap().meta}
 pub fn stats(&self)->DispatchStats{self.shared.state.lock().unwrap().stats.clone()}
 pub fn push_status(&self,m:StatusMeta)->PushResult{
  let mut s=self.shared.state.lock().unwrap();
  if s.closing{s.stats.closed_rejected+=1;return PushResult::Closed}
  if m.generation!=s.meta.generation||m.epoch!=s.meta.epoch{s.stats.stale_rejected+=1;return PushResult::Stale}
  if !m.valid(s.meta){s.stats.invalid_metadata+=1;return PushResult::Invalid}
  if s.status.replace(m).is_some(){s.stats.status_replaced+=1;}
  drop(s);self.shared.changed.notify_one();PushResult::Accepted
 }
 pub fn push_audio(&self,mut m:AudioMeta,d:Vec<u8>)->PushResult{
  let mut s=self.shared.state.lock().unwrap();
  if s.closing{s.stats.closed_rejected+=1;return PushResult::Closed}
  if m.generation!=s.meta.generation||m.epoch!=s.meta.epoch{s.stats.stale_rejected+=1;return PushResult::Stale}
  let meta=s.meta;
  if m.struct_size!=size_of::<AudioMeta>() as u32||m.flags&!AUDIO_DISCONTINUITY!=0||m.sample_rate!=meta.sample_rate||m.channels!=meta.channels||
    m.sample_format!=meta.sample_format||m.quality>5||([2,3].contains(&m.quality)&&meta.requested_room_mode!=ROOM_HYBRID)||m.frame_count==0||m.frame_count>1920||d.len()!=m.frame_count as usize*4||
    m.sample_position.saturating_add(u64::from(m.frame_count))>meta.total_audio_frames||
    m.pts_us!=(m.sample_position.saturating_mul(1_000_000)/u64::from(meta.sample_rate)) as i64||m.capture_mono_us<s.last_audio_capture{
   s.stats.invalid_metadata+=1;return PushResult::Invalid
  }
  if m.sequence!=s.next_audio||m.sample_position!=s.next_pos{s.stats.sequence_errors+=1;return PushResult::Invalid}
  s.next_audio+=1;s.next_pos+=u64::from(m.frame_count);s.last_audio_capture=m.capture_mono_us;
  if s.audio.len()>=s.limits.audio_cap{s.stats.queue_dropped_audio+=1;s.audio_gap=true;return PushResult::Full}
  if s.audio_gap{m.flags|=AUDIO_DISCONTINUITY;s.audio_gap=false;}
  s.audio.push_back((m,d,Instant::now()));s.stats.queued_audio+=1;s.stats.peak_audio=s.stats.peak_audio.max(s.audio.len());
  drop(s);self.shared.changed.notify_one();PushResult::Accepted
 }
 // A reliable, authenticated stop for this session video track only.
 // Wait for any already-started video callback; no new callbacks can begin
 // after the gate closes. The audio path stays independent.
 pub fn stop_video(&self)->bool{
  let _gate=self.shared.video_gate.lock().unwrap();let mut s=self.shared.state.lock().unwrap();
  if s.video_closed{return false} s.video_closed=true;s.stats.video_stop_signals+=1;
  let count=s.video.len() as u64;s.stats.revoked_video_queued+=count;s.video.clear();true
 }
 pub fn push_video(&self,mut m:VideoMeta,d:Vec<u8>)->PushResult{
  let mut s=self.shared.state.lock().unwrap();
  if s.closing{s.stats.closed_rejected+=1;return PushResult::Closed}
  if m.generation!=s.meta.generation||m.epoch!=s.meta.epoch{s.stats.stale_rejected+=1;return PushResult::Stale}
  if s.video_closed{s.stats.revoked_video_rejected+=1;return PushResult::Closed}
  let meta=s.meta;
  if m.struct_size!=size_of::<VideoMeta>() as u32||m.reserved!=0||m.flags&!(VIDEO_KEYFRAME|VIDEO_DISCONTINUITY)!=0||
    m.width!=meta.width||m.height!=meta.height||m.codec!=meta.video_codec||d.len()>MAX_AU||d.len()<4||
    !(d.starts_with(&[0,0,1])||d.starts_with(&[0,0,0,1]))||m.sequence>=meta.total_video_frames||
    m.pts_us!=(m.sequence.saturating_mul(1_000_000).saturating_mul(u64::from(meta.fps_den))/u64::from(meta.fps_num)) as i64||
    m.dts_us>m.pts_us||m.capture_mono_us<s.last_video_capture{
   s.stats.invalid_metadata+=1;return PushResult::Invalid
  }
  if m.sequence<s.next_video||m.sequence>s.next_video&&(m.flags&(VIDEO_KEYFRAME|VIDEO_DISCONTINUITY))!=(VIDEO_KEYFRAME|VIDEO_DISCONTINUITY){
   s.stats.sequence_errors+=1;return PushResult::Invalid
  }
  let gap=m.sequence-s.next_video;s.stats.video_gap_frames+=gap;s.next_video=m.sequence+1;s.last_video_capture=m.capture_mono_us;
  if s.video.len()>=s.limits.video_cap{s.stats.queue_dropped_video+=1;s.video_gap=true;return PushResult::Full}
  if s.video_gap{if m.flags&VIDEO_KEYFRAME==0{s.stats.queue_dropped_video+=1;return PushResult::Full}m.flags|=VIDEO_DISCONTINUITY;s.video_gap=false;}
  s.video.push_back((m,d,Instant::now()));s.stats.queued_video+=1;s.stats.peak_video=s.stats.peak_video.max(s.video.len());
  drop(s);self.shared.changed.notify_one();PushResult::Accepted
 }
}
enum Event{Status(StatusMeta),Audio(AudioMeta,Vec<u8>,Instant),Video(VideoMeta,Vec<u8>,Instant)}
pub struct Dispatcher{handle:Handle,thread:Option<JoinHandle<()>>}
impl Dispatcher{
 /// The factory runs on the dispatch worker: native decoder/sink state need
 /// not cross threads. No caller/RT thread ever invokes media callbacks.
 pub fn new(meta:SessionMeta,factory:impl FnOnce()->Box<dyn MediaSink>+Send+'static)->Result<Self,&'static str>{
  Self::new_with_limits(meta,DispatchLimits::default(),factory)
 }
 pub fn new_with_limits(meta:SessionMeta,limits:DispatchLimits,factory:impl FnOnce()->Box<dyn MediaSink>+Send+'static)->Result<Self,&'static str>{
  if !meta.valid(){return Err("invalid session")}
  let shared=Arc::new(Shared{state:Mutex::new(State{meta,stats:DispatchStats::default(),limits,audio:VecDeque::new(),video:VecDeque::new(),
   status:None,next_audio:0,next_pos:0,next_video:0,last_audio_capture:0,last_video_capture:0,audio_gap:true,video_gap:true,video_closed:false,closing:false,reason:0}),changed:Condvar::new(),video_gate:Mutex::new(())});
  let h=Handle{shared:shared.clone()};
  let (tx,rx)=std::sync::mpsc::sync_channel(1);
  let worker=thread::Builder::new().name("studio-media-dispatch".into()).spawn(move||{
   let mut sink=factory();let ok=sink.begin(&meta)==SinkStatus::Accepted;
   {let mut s=shared.state.lock().unwrap();if ok{s.stats.began+=1;}else{s.stats.begin_errors+=1;s.closing=true;}}
   let _=tx.send(ok);
   if !ok{return}
   let mut audio_streak=0;let mut gap_a=false;let mut gap_v=false;
   loop{
    let event={
     let mut s=shared.state.lock().unwrap();
     while s.status.is_none()&&s.audio.is_empty()&&s.video.is_empty()&&!s.closing{s=shared.changed.wait(s).unwrap();}
     if s.status.is_none()&&s.audio.is_empty()&&s.video.is_empty()&&s.closing{break}
     if let Some(m)=s.status.take(){Event::Status(m)}
     else if !s.video.is_empty()&&(s.audio.is_empty()||audio_streak>=8){
      audio_streak=0;let (m,d,t)=s.video.pop_front().unwrap();Event::Video(m,d,t)
     }else{
      audio_streak+=1;let (m,d,t)=s.audio.pop_front().unwrap();Event::Audio(m,d,t)
     }
    };
    let t=Instant::now();
    match event{
     Event::Status(m)=>{let r=sink.status(&m);let mut s=shared.state.lock().unwrap();if r==SinkStatus::Accepted{s.stats.status_accepted+=1;}else{s.stats.status_rejected+=1;}}
     Event::Audio(mut m,d,queued)=>{
      if limits.max_age.is_some_and(|age|queued.elapsed()>age){
       let mut s=shared.state.lock().unwrap();s.stats.stale_queue_audio+=1;s.stats.queue_dropped_audio+=1;gap_a=true;continue
      }
      if gap_a{m.flags|=AUDIO_DISCONTINUITY;gap_a=false;}
      let result=sink.audio(&m,&d);let mut s=shared.state.lock().unwrap();
      if m.flags&AUDIO_DISCONTINUITY!=0{s.stats.audio_discontinuities+=1;}
      match result{
       SinkStatus::Accepted|SinkStatus::AcceptedEvicted=>{
        s.stats.accepted_audio+=1;s.stats.audio_frames_accepted+=u64::from(m.frame_count);s.stats.quality_accepted[m.quality as usize]+=1;
        if result==SinkStatus::AcceptedEvicted{s.stats.sink_evicted_audio+=1;gap_a=true;}
       }
       _=>{s.stats.sink_rejected_audio+=1;gap_a=true;}
      }
      s.stats.max_callback_us=s.stats.max_callback_us.max(t.elapsed().as_micros());
     }
     Event::Video(mut m,d,queued)=>{
      let _gate=shared.video_gate.lock().unwrap();
      {let mut s=shared.state.lock().unwrap();if s.video_closed{s.stats.revoked_video_queued+=1;continue}}
      if limits.max_age.is_some_and(|age|queued.elapsed()>age){
       let mut s=shared.state.lock().unwrap();s.stats.stale_queue_video+=1;s.stats.queue_dropped_video+=1;gap_v=true;continue
      }
      if gap_v{
       if m.flags&VIDEO_KEYFRAME==0{let mut s=shared.state.lock().unwrap();s.stats.sink_rejected_video+=1;continue}
       m.flags|=VIDEO_DISCONTINUITY;gap_v=false;
      }
      let result=sink.video(&m,&d);let mut s=shared.state.lock().unwrap();
      if m.flags&VIDEO_DISCONTINUITY!=0{s.stats.video_discontinuities+=1;}
      match result{
       SinkStatus::Accepted|SinkStatus::AcceptedEvicted=>{s.stats.accepted_video+=1;if result==SinkStatus::AcceptedEvicted{s.stats.sink_evicted_video+=1;gap_v=true;}}
       _=>{s.stats.sink_rejected_video+=1;gap_v=true;}
      }
      s.stats.max_callback_us=s.stats.max_callback_us.max(t.elapsed().as_micros());
     }
    }
   }
   let reason=shared.state.lock().unwrap().reason;let end=sink.end(&meta,reason);
   let mut state=shared.state.lock().unwrap();if end==SinkStatus::Accepted{state.stats.ended+=1;}else{state.stats.end_errors+=1;}
  }).map_err(|_|"worker spawn failed")?;
  match rx.recv(){Ok(true)=>Ok(Self{handle:h,thread:Some(worker)}),_=>{let _=worker.join();Err("sink begin failed")}}
 }
 pub fn handle(&self)->Handle{self.handle.clone()}
 /// Graceful bounded-queue drain and join. Callbacks must be nonblocking.
 /// No callback after this returns. No media can enter a closed generation.
 pub fn stop(&mut self,reason:u32)->DispatchStats{
  if let Some(t)=self.thread.take(){
   {let mut s=self.handle.shared.state.lock().unwrap();s.closing=true;s.reason=reason;}self.handle.shared.changed.notify_all();let _=t.join();
  }
  self.handle.stats()
 }
}
impl Drop for Dispatcher{fn drop(&mut self){let _=self.stop(1);}}
#[cfg(test)]
mod tests{
 use super::*;
 struct Sink;
 impl MediaSink for Sink{fn begin(&mut self,_:&SessionMeta)->SinkStatus{SinkStatus::Accepted}
  fn audio(&mut self,_:&AudioMeta,_:&[u8])->SinkStatus{SinkStatus::Accepted}
  fn video(&mut self,_:&VideoMeta,_:&[u8])->SinkStatus{SinkStatus::Accepted}
  fn end(&mut self,_:&SessionMeta,_:u32)->SinkStatus{SinkStatus::Accepted}}
 #[test]fn generation_and_sequence_and_shutdown(){
  let s=SessionMeta::new(2,98,44100,64,64,30,240,2).with_room(ROOM_HYBRID,true);let mut d=Dispatcher::new(s,||Box::new(Sink)).unwrap();let h=d.handle();
  let mut bad=AudioMeta::new(s,0,0,120,0,Quality::Direct);bad.generation=1;assert_eq!(h.push_audio(bad,vec![0;480]),PushResult::Stale);
  assert_eq!(h.push_status(StatusMeta::new(s,ACTUAL_OPUS,REASON_CONGESTION,0)),PushResult::Accepted);
  let a=AudioMeta::new(s,0,0,120,2500,Quality::Direct);assert_eq!(h.push_audio(a,vec![0;480]),PushResult::Accepted);
  assert_eq!(h.push_audio(a,vec![0;480]),PushResult::Invalid);
  let b=AudioMeta::new(s,1,120,120,5200,Quality::DecodedOpus);assert_eq!(h.push_audio(b,vec![0;480]),PushResult::Accepted);
  let stats=d.stop(0);assert_eq!(stats.accepted_audio,2);assert_eq!(stats.audio_frames_accepted,240);assert_eq!(stats.ended,1);
  assert_eq!(stats.quality_accepted[Quality::DecodedOpus as usize],1);assert_eq!(h.push_audio(a,vec![0;480]),PushResult::Closed);assert_eq!(h.stats().accepted_audio,2);
 }

 #[test]fn authenticated_video_stop_does_not_stop_audio_or_allow_late_video(){
  let s=SessionMeta::new(1,7,48000,64,64,30,240,2);
  let mut d=Dispatcher::new(s,||Box::new(Sink)).unwrap();let h=d.handle();
  assert!(h.stop_video());assert!(!h.stop_video());
  assert_eq!(h.push_video(VideoMeta::new(s,0,0,true,true),vec![0,0,1,5]),PushResult::Closed);
  assert_eq!(h.push_audio(AudioMeta::new(s,0,0,120,2500,Quality::Direct),vec![0;480]),PushResult::Accepted);
  assert_eq!(h.push_audio(AudioMeta::new(s,1,120,120,5000,Quality::Direct),vec![0;480]),PushResult::Accepted);
  let x=d.stop(0);assert_eq!(x.video_stop_signals,1);assert_eq!(x.revoked_video_rejected,1);assert_eq!(x.accepted_video,0);assert_eq!(x.accepted_audio,2);
 }
 #[test]fn owner_policy_and_unsupported_profiles_are_not_overridden(){
  let s=SessionMeta::new(1,9,48000,64,64,30,120,1);
  let mut forbidden=s;forbidden.music_authorized=0;
  assert!(Dispatcher::new(forbidden,||Box::new(Sink)).is_err());
  forbidden=s;forbidden.talkback_authorized=1;
  assert!(Dispatcher::new(forbidden,||Box::new(Sink)).is_err());
  forbidden=s;forbidden.sample_format=2;
  assert!(Dispatcher::new(forbidden,||Box::new(Sink)).is_err());
  assert!(Dispatcher::new(s.with_room(ROOM_OPUS,false),||Box::new(Sink)).is_err());
  let mut d=Dispatcher::new(s,||Box::new(Sink)).unwrap();let h=d.handle();
  assert_eq!(h.push_status(StatusMeta::new(s,ACTUAL_OPUS,REASON_CONGESTION,0)),PushResult::Invalid);
  let lossy=AudioMeta::new(s,0,0,120,2500,Quality::DecodedOpus);
  assert_eq!(h.push_audio(lossy,vec![0;480]),PushResult::Invalid);
  assert_eq!(h.push_audio(AudioMeta::new(s,0,0,120,2500,Quality::Direct),vec![0;480]),PushResult::Accepted);
  let stats=d.stop(0);assert_eq!(stats.accepted_audio,1);assert_eq!(stats.invalid_metadata,2);
 }
 #[test]fn bounded_worker_backpressure_is_visible(){
  use std::sync::mpsc::{channel,Receiver,Sender};
  struct Slow{entered:Sender<()>,release:Receiver<()>}
  impl MediaSink for Slow{
   fn begin(&mut self,_:&SessionMeta)->SinkStatus{SinkStatus::Accepted}
   fn audio(&mut self,m:&AudioMeta,_:&[u8])->SinkStatus{
    if m.sequence==0{let _=self.entered.send(());if self.release.recv_timeout(std::time::Duration::from_secs(3)).is_err(){return SinkStatus::Rejected}}
    SinkStatus::Accepted
   }
   fn video(&mut self,_:&VideoMeta,_:&[u8])->SinkStatus{SinkStatus::Accepted}
   fn end(&mut self,_:&SessionMeta,_:u32)->SinkStatus{SinkStatus::Accepted}
  }
  let s=SessionMeta::new(1,9,48000,64,64,30,120*20,1);
  let (entered,wait)=channel();let (release,gate)=channel();
  let mut d=Dispatcher::new(s,move||Box::new(Slow{entered,release:gate})).unwrap();let h=d.handle();
  let push=|i:u64|h.push_audio(AudioMeta::new(s,i,i*120,120,(i+1)*2500,Quality::Direct),vec![0;480]);
  assert_eq!(push(0),PushResult::Accepted);wait.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
  for i in 1..=16{assert_eq!(push(i),PushResult::Accepted);}
  assert_eq!(push(17),PushResult::Full);release.send(()).unwrap();
  let stats=d.stop(0);assert_eq!(stats.peak_audio,16);assert_eq!(stats.queue_dropped_audio,1);assert_eq!(stats.accepted_audio,17);assert_eq!(stats.sink_rejected_audio,0);
 }
 #[test]fn localhost_callback_queue_expiration_is_explicit(){
  use std::sync::mpsc::{channel,Receiver,Sender};
  struct Slow{entered:Sender<()>,release:Receiver<()>}
  impl MediaSink for Slow{
   fn begin(&mut self,_:&SessionMeta)->SinkStatus{SinkStatus::Accepted}
   fn audio(&mut self,m:&AudioMeta,_:&[u8])->SinkStatus{
    if m.sequence==0{let _=self.entered.send(());let _=self.release.recv_timeout(std::time::Duration::from_secs(2));}
    SinkStatus::Accepted
   }
   fn video(&mut self,_:&VideoMeta,_:&[u8])->SinkStatus{SinkStatus::Accepted}
   fn end(&mut self,_:&SessionMeta,_:u32)->SinkStatus{SinkStatus::Accepted}
  }
  let s=SessionMeta::new(1,9,48000,64,64,30,240,1);
  let (entered,wait)=channel();let (release,gate)=channel();
  let mut d=Dispatcher::new_with_limits(s,DispatchLimits::localhost_catchup(),move||Box::new(Slow{entered,release:gate})).unwrap();let h=d.handle();
  assert_eq!(h.push_audio(AudioMeta::new(s,0,0,120,2500,Quality::Direct),vec![0;480]),PushResult::Accepted);
  wait.recv_timeout(std::time::Duration::from_secs(1)).unwrap();
  assert_eq!(h.push_audio(AudioMeta::new(s,1,120,120,5000,Quality::Direct),vec![0;480]),PushResult::Accepted);
  std::thread::sleep(std::time::Duration::from_millis(70));release.send(()).unwrap();
  let stats=d.stop(0);assert_eq!(stats.accepted_audio,1);assert_eq!(stats.stale_queue_audio,1);assert_eq!(stats.queue_dropped_audio,1);
 }
 #[test]fn c_abi_layout(){assert_eq!(trta_adapter_abi_version(),ABI_VERSION);assert_eq!(trta_session_meta_size(),96);assert_eq!(trta_status_meta_size(),40);assert_eq!(trta_callbacks_size(),56);assert_eq!(trta_audio_meta_size(),72);assert_eq!(trta_video_meta_size(),72);}
}
