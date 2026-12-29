// SPDX-License-Identifier: AGPL-3.0-or-later
//! Network-worker scheduler; accepts opaque pre-encoded packet bytes plus a
//! monotonic timestamp/deadline. Never call it in a real-time device callback.
//! This is an experimental Rust interface, not the viewer's future stable ABI.
use std::collections::VecDeque;
use serde::Serialize;
use crate::wire::{Kind,Packet,Profile};

pub const AUDIO_CAP:usize=8;
pub const VIDEO_FRAMES_CAP:usize=2;
pub const QUINN_BUFFER:usize=6144;
pub const VIDEO_FLOOR_BPS:u64=240_000;
pub const VIDEO_MAX_BPS:u64=3_000_000;
const VIDEO_BURST_BYTES:f64=3000.0;
const VIDEO_FAIR_US:u64=45_000;
const AUDIO_REPLACE_US:u64=15_000;
#[derive(Clone,Debug,Default,Serialize)]
pub struct QueueStats{
 pub generated:[u64;2],pub submitted:[u64;2],pub submitted_body_bytes:[u64;2],
 pub evicted:[u64;2],pub expired:[u64;2],pub api_errors:[u64;2],
 pub forced_replace_audio:u64,pub audio_backpressure_ticks:u64,pub video_backpressure_ticks:u64,
 pub video_frames_evicted:u64,pub video_frames_expired:u64,pub partial_frames_discarded:u64,
 pub fair_video_picks:u64,pub peak_audio_packets:usize,pub peak_video_frames:usize,
 pub peak_video_packets:usize,pub min_transport_space:usize,
 pub max_app_age_us:[u64;2],
}
struct VideoFrame{packets:VecDeque<Packet>,started:bool}
pub struct Scheduled{pub packet:Packet,pub replace_older:bool}
pub struct Scheduler{
 audio:VecDeque<Packet>,video:VecDeque<VideoFrame>,audio_reserve:usize,
 credit:f64,last_credit_us:u64,last_video_us:u64,video_bps:u64,
 pub stats:QueueStats,
}
impl Scheduler{
 pub fn new(profile:Profile,rate:u64)->Self{
  Self{audio:VecDeque::with_capacity(AUDIO_CAP),video:VecDeque::with_capacity(VIDEO_FRAMES_CAP),
   audio_reserve:2*(profile.body()+crate::wire::HEADER),credit:1000.0,last_credit_us:0,
   last_video_us:0,video_bps:rate,stats:QueueStats{min_transport_space:QUINN_BUFFER,..Default::default()}}
 }
 pub fn set_video_rate(&mut self,rate:u64){self.video_bps=rate.clamp(VIDEO_FLOOR_BPS,VIDEO_MAX_BPS);}
 pub fn enqueue_audio(&mut self,p:Packet){
  assert_eq!(p.kind,Kind::Audio);self.stats.generated[0]+=1;
  if self.audio.len()>=AUDIO_CAP{self.audio.pop_front();self.stats.evicted[0]+=1;}
  self.audio.push_back(p);self.stats.peak_audio_packets=self.stats.peak_audio_packets.max(self.audio.len());
 }
 pub fn enqueue_video(&mut self,packets:Vec<Packet>){
  assert!(!packets.is_empty()&&packets.len()<=13&&packets.iter().all(|p|p.kind==Kind::Video));
  self.stats.generated[1]+=packets.len() as u64;
  if self.video.len()>=VIDEO_FRAMES_CAP{
   let old=self.video.pop_front().unwrap();self.stats.evicted[1]+=old.packets.len() as u64;
   self.stats.video_frames_evicted+=1;if old.started{self.stats.partial_frames_discarded+=1;}
  }
  self.video.push_back(VideoFrame{packets:packets.into(),started:false});
  self.stats.peak_video_frames=self.stats.peak_video_frames.max(self.video.len());
  self.stats.peak_video_packets=self.stats.peak_video_packets.max(self.video.iter().map(|f|f.packets.len()).sum());
 }
 fn expire(&mut self,now:u64){
  while self.audio.front().is_some_and(|p|now>p.expires_us()){
   self.audio.pop_front();self.stats.expired[0]+=1;
  }
  while self.video.front().and_then(|f|f.packets.front()).is_some_and(|p|now>p.expires_us()){
   let old=self.video.pop_front().unwrap();self.stats.expired[1]+=old.packets.len() as u64;
   self.stats.video_frames_expired+=1;if old.started{self.stats.partial_frames_discarded+=1;}
  }
 }
 fn refill(&mut self,now:u64){
  let dt=now.saturating_sub(self.last_credit_us);
  self.credit=(self.credit+dt as f64*self.video_bps as f64/8_000_000.0).min(VIDEO_BURST_BYTES);
  self.last_credit_us=now;
 }
 fn video_ready(&self,space:usize)->bool{
  self.video.front().and_then(|f|f.packets.front()).is_some_and(|p|
   self.credit>=p.body_len() as f64&&space>=p.bytes.len()+self.audio_reserve)
 }
 fn take_video(&mut self,now:u64,fair:bool)->Scheduled{
  let f=self.video.front_mut().unwrap();f.started=true;let p=f.packets.pop_front().unwrap();
  if f.packets.is_empty(){self.video.pop_front();}
  self.credit-=p.body_len() as f64;self.last_video_us=now;
  if fair{self.stats.fair_video_picks+=1;}
  Scheduled{packet:p,replace_older:false}
 }
 /// Poll at monotonic sender time. Quinn space is an instantaneous snapshot:
 /// callers must serialize DATAGRAM submissions through this one worker.
 /// Video must leave at least two audio datagrams of carrier buffer space.
 /// If a queued audio frame ages while the carrier is full, nonblocking
 /// replacement may evict the carrier's oldest unsent datagram. Exact victim
 /// identity is not exported by Quinn; the counter is a replacement attempt.
 pub fn poll(&mut self,now:u64,space:usize)->Option<Scheduled>{
  self.expire(now);self.refill(now);self.stats.min_transport_space=self.stats.min_transport_space.min(space);
  let video_ready=self.video_ready(space);
  // A reserved periodic opportunity prevents strict audio-first starvation
  // as long as carrier space exists. QUIC congestion can still prevent it.
  if video_ready&&now.saturating_sub(self.last_video_us)>=VIDEO_FAIR_US{
   return Some(self.take_video(now,true))
  }
  if let Some(a)=self.audio.front(){
   if a.bytes.len()<=space{
    return Some(Scheduled{packet:self.audio.pop_front().unwrap(),replace_older:false})
   }
   self.stats.audio_backpressure_ticks+=1;
   if now.saturating_sub(a.captured_us)>=AUDIO_REPLACE_US{
    let p=self.audio.pop_front().unwrap();self.stats.forced_replace_audio+=1;
    return Some(Scheduled{packet:p,replace_older:true})
   }
  }
  if video_ready{return Some(self.take_video(now,false))}
  if self.video.front().and_then(|f|f.packets.front()).is_some_and(|p|space<p.bytes.len()+self.audio_reserve){
   self.stats.video_backpressure_ticks+=1;
  }
  None
 }
 pub fn account(&mut self,p:&Scheduled,now:u64,success:bool){
  let k=p.packet.kind.index();
  self.stats.max_app_age_us[k]=self.stats.max_app_age_us[k].max(now.saturating_sub(p.packet.captured_us));
  if success{self.stats.submitted[k]+=1;self.stats.submitted_body_bytes[k]+=p.packet.body_len() as u64;}
  else{self.stats.api_errors[k]+=1;}
 }
 pub fn empty(&self)->bool{self.audio.is_empty()&&self.video.is_empty()}
}
#[derive(Clone,Copy,Debug,Default)]
pub struct Feedback{pub audio_late:u64,pub audio_ontime:u64,pub video_ontime_bytes:u64}
#[derive(Clone,Copy,Debug,Default)]
pub struct PathFeedback{pub cwnd:u64,pub rtt_us:u64,pub lost:u64}
#[derive(Clone,Debug,Default,Serialize)]
pub struct RateSample{
 pub at_us:u64,pub rate_bps:u64,pub capacity_est_bps:u64,pub audio_reserve_bps:u64,
 pub lost_delta:u64,pub late_delta:u64,pub pressure_delta:u64,pub overload:bool,
 pub receiver_audio_ontime:u64,pub receiver_video_ontime_bytes:u64,
}
pub struct RateController{
 pub rate_bps:u64,profile:Profile,last_lost:u64,last_late:u64,last_pressure:u64,
 pub samples:Vec<RateSample>,pub overload_intervals:u64,
}
impl RateController{
 pub fn new(profile:Profile)->Self{Self{rate_bps:800_000,profile,last_lost:0,last_late:0,
  last_pressure:0,samples:Vec::new(),overload_intervals:0}}
 pub fn update(&mut self,at_us:u64,path:PathFeedback,rx:Feedback,queue:&QueueStats)->u64{
  // This is an application bitrate heuristic, not a replacement congestion
  // controller; Quinn's own RFC-compliant transport retains the final say.
  let cap=path.cwnd.saturating_mul(8).saturating_mul(760_000)/path.rtt_us.max(1_000);
  let reserve=self.profile.reserve_bps()+60_000;
  let spare=cap.saturating_sub(reserve);
  let ceiling=spare.clamp(VIDEO_FLOOR_BPS,VIDEO_MAX_BPS);
  let lost=path.lost.saturating_sub(self.last_lost);
  let late=rx.audio_late.saturating_sub(self.last_late);
  let pressure=queue.evicted[0]+queue.expired[0]+queue.forced_replace_audio;
  let dp=pressure.saturating_sub(self.last_pressure);
  let overload=spare<VIDEO_FLOOR_BPS||dp>0||late>0;
  if overload{self.overload_intervals+=1;}
  if lost>=2||dp>0||late>0{self.rate_bps=(self.rate_bps*3/4).max(VIDEO_FLOOR_BPS).min(ceiling);}
  else if self.rate_bps>ceiling{self.rate_bps=ceiling;}
  else{self.rate_bps=(self.rate_bps+180_000).min(ceiling);}
  self.last_lost=path.lost;self.last_late=rx.audio_late;self.last_pressure=pressure;
  self.samples.push(RateSample{at_us,rate_bps:self.rate_bps,capacity_est_bps:cap,
   audio_reserve_bps:reserve,lost_delta:lost,late_delta:late,pressure_delta:dp,overload,
   receiver_audio_ontime:rx.audio_ontime,receiver_video_ontime_bytes:rx.video_ontime_bytes});
  self.rate_bps
 }
}
#[cfg(test)]
mod tests{
 use super::*;use crate::wire::make;
 fn audio(seq:u32,at:u64)->Packet{make(Kind::Audio,Profile::Pcm4416,1,seq,seq,0,1,at,480)}
 fn video(seq:u32,at:u64)->Vec<Packet>{vec![make(Kind::Video,Profile::Pcm4416,1,seq,seq,0,1,at,1000)]}
 #[test]fn bounded_and_expired(){
  let mut q=Scheduler::new(Profile::Pcm4416,VIDEO_FLOOR_BPS);
  for x in 0..10{q.enqueue_audio(audio(x,0));}
  assert_eq!(q.stats.evicted[0],2);assert_eq!(q.stats.peak_audio_packets,8);
  assert!(q.poll(60_000,QUINN_BUFFER).is_none());assert_eq!(q.stats.expired[0],8);
  for x in 0..3{q.enqueue_video(video(x,60_000));}
  assert_eq!(q.stats.video_frames_evicted,1);assert_eq!(q.stats.peak_video_frames,2);
  assert!(q.poll(140_000,QUINN_BUFFER).is_none());assert_eq!(q.stats.video_frames_expired,2);
 }
 #[test]fn video_fairness_and_reserve(){
  let mut q=Scheduler::new(Profile::Pcm4416,VIDEO_FLOOR_BPS);
  q.enqueue_audio(audio(0,40_000));q.enqueue_video(video(0,40_000));
  assert_eq!(q.poll(40_000,QUINN_BUFFER).unwrap().packet.kind,Kind::Audio);
  q.enqueue_audio(audio(1,45_000));let v=q.poll(45_000,QUINN_BUFFER).unwrap();
  assert_eq!(v.packet.kind,Kind::Video);assert_eq!(q.stats.fair_video_picks,1);
  assert_eq!(q.poll(45_000,QUINN_BUFFER).unwrap().packet.kind,Kind::Audio);
  q.enqueue_video(video(1,50_000));assert!(q.poll(90_000,1040).is_none());
 }
 #[test]fn nonblocking_audio_replacement(){
  let mut q=Scheduler::new(Profile::Pcm4416,VIDEO_FLOOR_BPS);q.enqueue_audio(audio(0,0));
  assert!(q.poll(5_000,0).is_none());let p=q.poll(16_000,0).unwrap();
  assert!(p.replace_older);assert_eq!(q.stats.forced_replace_audio,1);
 }
 #[test]fn adaptive_rate_never_disables_video(){
  let mut c=RateController::new(Profile::Pcm4416);
  let high=PathFeedback{cwnd:150000,rtt_us:100000,lost:0};
  let low=PathFeedback{cwnd:12000,rtt_us:120000,lost:5};
  let q=QueueStats::default();
  assert!(c.update(250000,high,Feedback::default(),&q)>800000);
  assert_eq!(c.update(500000,low,Feedback::default(),&q),VIDEO_FLOOR_BPS);
  assert!(c.samples.last().unwrap().overload);
 }
}
