// SPDX-License-Identifier: AGPL-3.0-or-later
//! Original synthetic test bars/PCM, actual OpenH264 Annex-B access units and
//! actual authenticated QUIC media. The decoder is a fixture, not a viewer.
use super::*;
use openh264::{OpenH264API,encoder::{Encoder,EncoderConfig,BitRate,FrameRate,IntraFramePeriod,Profile},decoder::Decoder,formats::{RgbSliceU8,YUVBuffer,YUVSource}};
use std::{ffi::c_void,mem::size_of};
use adapter::{CallbacksV1,CallbackSink,SinkStatus,VideoMeta,StatusMeta,VIDEO_KEYFRAME,VIDEO_DISCONTINUITY,ABI_VERSION};

fn nal_ranges(b:&[u8])->Vec<(u8,usize,usize)>{
 let mut starts=Vec::new();let mut i=0;
 while i+3<b.len(){
  let n=if b[i..].starts_with(&[0,0,0,1]){4}else if b[i..].starts_with(&[0,0,1]){3}else{0};
  if n>0&&i+n<b.len(){starts.push((b[i+n]&31,i));i+=n;}else{i+=1;}
 }
 starts.iter().enumerate().map(|(i,(t,a))|(*t,*a,starts.get(i+1).map_or(b.len(),|x|x.1))).collect()
}
fn h264_fixture(frames:u32)->Result<Arc<Vec<Bytes>>>{
 let cfg=EncoderConfig::new().bitrate(BitRate::from_bps(300_000)).max_frame_rate(FrameRate::from_hz(30.0))
  .skip_frames(false).intra_frame_period(IntraFramePeriod::from_num_frames(1)).profile(Profile::Baseline).num_threads(1);
 let mut enc=Encoder::with_api_config(OpenH264API::from_source(),cfg).map_err(|e|anyhow!("{e:?}"))?;
 let mut out=Vec::new();let mut sps=Vec::new();let mut pps=Vec::new();
 for f in 0..frames{
  let mut rgb=vec![0u8;64*64*3];
  for y in 0..64usize{for x in 0..64usize{
   let pos=(y*64+x)*3;let band=(x/8+f as usize/3)%8;let marker=(x+64-f as usize%64)%64<5;
   rgb[pos]=if marker{245}else{(band*29) as u8};rgb[pos+1]=if marker{20}else{(y*3+band*5) as u8};rgb[pos+2]=(255-band*28) as u8;
  }}
  if f>0{enc.force_intra_frame();}
  let yuv=YUVBuffer::from_rgb_source(RgbSliceU8::new(&rgb,(64,64)));
  let mut au=enc.encode(&yuv).map_err(|e|anyhow!("{e:?}"))?.to_vec();
  let nals=nal_ranges(&au);let mut have_sps=false;let mut have_pps=false;
  for (t,a,b) in nals.iter().copied(){if t==7{sps=au[a..b].to_vec();have_sps=true;}if t==8{pps=au[a..b].to_vec();have_pps=true;}}
  if !nals.iter().any(|x|x.0==5)||sps.is_empty()||pps.is_empty(){bail!("fixture requires independently decodable IDR")}
  if !have_sps||!have_pps{let mut full=Vec::new();if !have_sps{full.extend(&sps);}if !have_pps{full.extend(&pps);}full.extend(au);au=full;}
  if au.len()>13*wire::MAX_BODY{bail!("fixture exceeds datagram fragmentation bound")}
  out.push(Bytes::from(au));
 }
 Ok(Arc::new(out))
}
#[derive(Clone,Debug,Default,Serialize)]
struct Observed{
 generation:u64,epoch:u64,rate:u32,requested:u32,initial:u32,starts:u32,ends:u32,
 audio_blocks:u64,audio_frames:u64,exact:u64,opus:u64,conceal:u64,video_access_units:u64,decoded_frames:u64,
 errors:u64,first_audio_pts:Option<i64>,last_audio_pts:Option<i64>,first_video_pts:Option<i64>,last_video_pts:Option<i64>,
 modes:Vec<[u32;3]>,last_audio_seq:Option<u64>,last_video_seq:Option<u64>,exact_data_mismatch:u64,video_data_mismatch:u64,
}
type Record=Arc<Mutex<Observed>>;
struct FixtureSink{rec:Record,s:SessionMeta,signal:Arc<Signal>,oracle:Arc<Vec<Bytes>>,decoder:Decoder}
impl FixtureSink{
 fn new(rec:Record,s:SessionMeta,signal:Arc<Signal>,oracle:Arc<Vec<Bytes>>)->Self{
  Self{rec,s,signal,oracle,decoder:Decoder::new().expect("OpenH264 fixture decoder")}
 }
}
impl MediaSink for FixtureSink{
 fn begin(&mut self,s:&SessionMeta)->SinkStatus{
  let mut r=self.rec.lock().unwrap();
  if r.starts!=0||s.generation!=self.s.generation||s.music_authorized!=1||s.talkback_authorized!=0{r.errors+=1;return SinkStatus::Rejected}
  r.starts=1;r.generation=s.generation;r.epoch=s.epoch;r.rate=s.sample_rate;r.requested=s.requested_room_mode;r.initial=s.initial_actual_mode;
  r.modes.push([s.initial_actual_mode,s.initial_reason,4]);SinkStatus::Accepted
 }
 fn audio(&mut self,m:&AudioMeta,d:&[u8])->SinkStatus{
  let mut r=self.rec.lock().unwrap();
  let expected=r.last_audio_seq.map_or(0,|x|x+1);
  if r.ends!=0||m.generation!=self.s.generation||m.epoch!=self.s.epoch||m.sequence!=expected||m.sample_position!=r.audio_frames||
   m.pts_us!=((m.sample_position*1_000_000)/u64::from(self.s.sample_rate)) as i64||m.frame_count!=PCM_FRAMES as u32||d.len()!=PCM_FRAMES*4{
   r.errors+=1;return SinkStatus::Rejected
  }
  if m.quality<=1{
   if d!=self.signal.pcm(m.sequence as u32).as_slice(){r.exact_data_mismatch+=1;return SinkStatus::Rejected}
   r.exact+=1;
  }else if m.quality==2{r.opus+=1;}else{r.conceal+=1;}
  r.audio_blocks+=1;r.audio_frames+=u64::from(m.frame_count);r.last_audio_seq=Some(m.sequence);
  if r.first_audio_pts.is_none(){r.first_audio_pts=Some(m.pts_us);}r.last_audio_pts=Some(m.pts_us);SinkStatus::Accepted
 }
 fn video(&mut self,m:&VideoMeta,d:&[u8])->SinkStatus{
  let mut r=self.rec.lock().unwrap();
  let next=r.last_video_seq.map_or(0,|x|x+1);
  if r.ends!=0||m.generation!=self.s.generation||m.epoch!=self.s.epoch||m.sequence<next||
   m.sequence>next&&m.flags&VIDEO_DISCONTINUITY==0||m.flags&VIDEO_KEYFRAME==0||m.pts_us!=(m.sequence*1_000_000/30) as i64||m.dts_us!=m.pts_us{
   r.errors+=1;return SinkStatus::Rejected
  }
  if self.oracle.get(m.sequence as usize).map(|x|x.as_ref())!=Some(d){r.video_data_mismatch+=1;return SinkStatus::Rejected}
  match self.decoder.decode(d){
   Ok(Some(y)) if y.dimensions()==(64,64)=>{r.decoded_frames+=1;},
   Ok(None)=>{},
   _=>{r.errors+=1;return SinkStatus::Rejected},
  }
  r.video_access_units+=1;r.last_video_seq=Some(m.sequence);
  if r.first_video_pts.is_none(){r.first_video_pts=Some(m.pts_us);}r.last_video_pts=Some(m.pts_us);SinkStatus::Accepted
 }
 fn status(&mut self,m:&StatusMeta)->SinkStatus{
  let mut r=self.rec.lock().unwrap();
  if r.ends!=0||m.generation!=r.generation||m.epoch!=r.epoch||m.requested_room_mode!=r.requested{r.errors+=1;return SinkStatus::Rejected}
  r.modes.push([m.actual_mode,m.reason,m.pcm_level]);SinkStatus::Accepted
 }
 fn end(&mut self,s:&SessionMeta,reason:u32)->SinkStatus{
  let mut r=self.rec.lock().unwrap();
  if s.generation!=r.generation||s.epoch!=r.epoch||reason!=0||r.ends!=0{r.errors+=1;return SinkStatus::Rejected}
  match self.decoder.flush_remaining(){Ok(images)=>{for y in images{if y.dimensions()!=(64,64){r.errors+=1;}else{r.decoded_frames+=1;}}},Err(_)=>r.errors+=1}
  r.ends=1;SinkStatus::Accepted
 }
}
// Exercise the C-compatible callback table (same worker and lifetime rule as
// the eventual external TRV bridge). This wrapper owns the pointed-to sink.
struct CFixture{bridge:CallbackSink,_owned:Box<FixtureSink>}
unsafe extern "C" fn on_begin(p:*mut c_void,m:*const SessionMeta)->i32{unsafe{(&mut *p.cast::<FixtureSink>()).begin(&*m).code()}}
unsafe extern "C" fn on_audio(p:*mut c_void,m:*const AudioMeta,d:*const u8,n:usize)->i32{unsafe{(&mut *p.cast::<FixtureSink>()).audio(&*m,std::slice::from_raw_parts(d,n)).code()}}
unsafe extern "C" fn on_video(p:*mut c_void,m:*const VideoMeta,d:*const u8,n:usize)->i32{unsafe{(&mut *p.cast::<FixtureSink>()).video(&*m,std::slice::from_raw_parts(d,n)).code()}}
unsafe extern "C" fn on_status(p:*mut c_void,m:*const StatusMeta)->i32{unsafe{(&mut *p.cast::<FixtureSink>()).status(&*m).code()}}
unsafe extern "C" fn on_end(p:*mut c_void,m:*const SessionMeta,r:u32)->i32{unsafe{(&mut *p.cast::<FixtureSink>()).end(&*m,r).code()}}
impl CFixture{
 fn new(s:FixtureSink)->Self{
  let mut owned=Box::new(s);let table=CallbacksV1{struct_size:size_of::<CallbacksV1>() as u32,abi_version:ABI_VERSION,user_data:(&mut *owned as *mut FixtureSink).cast(),
  begin:Some(on_begin),audio:Some(on_audio),video:Some(on_video),status:Some(on_status),end:Some(on_end)};
  Self{bridge:unsafe{CallbackSink::new(table).expect("fixture callback table")},_owned:owned}
 }
}
impl MediaSink for CFixture{
 fn begin(&mut self,m:&SessionMeta)->SinkStatus{self.bridge.begin(m)}
 fn audio(&mut self,m:&AudioMeta,d:&[u8])->SinkStatus{self.bridge.audio(m,d)}
 fn video(&mut self,m:&VideoMeta,d:&[u8])->SinkStatus{self.bridge.video(m,d)}
 fn status(&mut self,m:&StatusMeta)->SinkStatus{self.bridge.status(m)}
 fn end(&mut self,m:&SessionMeta,r:u32)->SinkStatus{self.bridge.end(m,r)}
}
pub async fn smoke()->Result<()>{
 let path=p(0,0,0,6_000_000,[NONE;2]);
 let cases=[
  (c("adapter-trait-pcm48",R,Mode::Raw,path),2,false),
  (Case{name:"adapter-cabi-pcm44-drift",rate:L,mode:Mode::Raw,path,drift_ppm:250,long_seconds:0},4,true),
  (c("adapter-cabi-hybrid-gap",R,Mode::Guard192,p(25,75,5,6_000_000,GAP)),5,true),
 ];
 let mut prior=None;
 for (i,(case,seconds,cabi)) in cases.into_iter().enumerate(){
  let rec=Arc::new(Mutex::new(Observed::default()));let owned=rec.clone();
  let video=h264_fixture(seconds*30)?;
  let total_au_bytes:usize=video.iter().map(|x|x.len()).sum();let max_au=video.iter().map(|x|x.len()).max().unwrap_or(0);
  let factory=Box::new(move|meta:SessionMeta,signal:Arc<Signal>,oracle:Arc<Vec<Bytes>>|->Box<dyn MediaSink>{
   let s=FixtureSink::new(owned,meta,signal,oracle);if cabi{Box::new(CFixture::new(s))}else{Box::new(s)}
  });
  let plan=AdapterPlan{generation:(i+1) as u64,video,previous:prior,factory};
  let r=timeout(Duration::from_secs(u64::from(seconds)+20),run_case(case,seconds,Some(plan))).await??;
  assert_report(&r)?;
  let obs=rec.lock().unwrap().clone();let a=r.adapter.as_ref().ok_or_else(||anyhow!("adapter report missing"))?;let d=&a.dispatch;
  println!("{}",serde_json::json!({"adapter_smoke":{"case":case.name,"c_callback_table":cabi,"fixture_total_au_bytes":total_au_bytes,"fixture_max_au_bytes":max_au,"observed":obs,"adapter":a,"network":r.case.path,"source_clock_delta_ms":r.source_clock_delta_ms,"exact":r.exact_fraction,"opus":r.opus_repair_fraction,"conceal":r.conceal_fraction,"playout":r.receiver.playout_age,"ctrl":r.control,"guard_switches":r.guard_switches}}));
  if obs.errors!=0||obs.exact_data_mismatch!=0||obs.video_data_mismatch!=0||obs.starts!=1||obs.ends!=1||obs.first_audio_pts!=Some(0)||
   obs.audio_blocks!=u64::from(r.pcm_blocks)||obs.audio_frames!=u64::from(r.pcm_blocks)*PCM_FRAMES as u64||
   obs.exact!=r.receiver.direct_blocks+r.receiver.fec_exact_blocks||obs.opus!=r.receiver.opus_repair_blocks||
   obs.conceal!=r.receiver.opus_plc_blocks+r.receiver.fade_blocks+r.receiver.muted_blocks||
   obs.decoded_frames!=obs.video_access_units||obs.video_access_units!=a.receiver.assembled_video||
   a.receiver.assembled_video+a.receiver.missing_video!=u64::from(seconds)*30||a.receiver.peak_frames>16||
   d.queue_dropped_audio!=0||d.queue_dropped_video!=0||d.sequence_errors!=0||d.invalid_metadata!=0||
   d.sink_rejected_audio!=0||d.sink_rejected_video!=0||d.status_rejected!=0||!a.closed_rejected||(i>0&&!a.stale_rejected){
   bail!("adapter payload/sequence/lifecycle invariant")
  }
  if case.name.contains("pcm")&&(obs.exact!=obs.audio_blocks||obs.video_access_units!=u64::from(seconds)*30||r.control.received!=r.control.planned){
   bail!("clean adapter exact/audio/video/control gate")
  }
  if case.name.contains("hybrid")&&(obs.opus==0||obs.conceal==0||obs.video_access_units==0||obs.modes.len()<2||obs.requested!=adapter::ROOM_HYBRID){
   bail!("impaired adapter did not exercise fallback/status/audio+video")
  }
  prior=Some((a.generation,a.epoch));
 }
 Ok(())
}
