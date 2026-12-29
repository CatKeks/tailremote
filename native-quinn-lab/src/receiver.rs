// SPDX-License-Identifier: AGPL-3.0-or-later
use crate::{scheduler::Feedback,wire::{self,Kind,Profile,Replay}};
use serde::Serialize;
use std::sync::{Arc,Mutex};
use tokio::time::{Instant,timeout_at};
use quinn::Connection;
#[derive(Clone,Debug,Default,Serialize)]
pub struct Age{pub p50_ms:f64,p95_ms:f64,p99_ms:f64,max_ms:f64}
pub fn ages(mut x:Vec<u64>)->Age{
 if x.is_empty(){return Age::default()}x.sort_unstable();
 let at=|p:usize|x[((p*x.len()+99)/100).saturating_sub(1)] as f64/1000.0;
 Age{p50_ms:at(50),p95_ms:at(95),p99_ms:at(99),max_ms:at(100)}
}
#[derive(Clone,Debug,Default,Serialize)]
pub struct RxMetrics{
 pub exact:[u64;2],pub ontime:[u64;2],pub late:[u64;2],pub reordered:[u64;2],
 pub exact_body_bytes:[u64;2],pub ontime_body_bytes:[u64;2],
 pub invalid:u64,pub replay:u64,pub audio_age:Age,pub video_age:Age,
 pub complete_video_frames:u64,pub exact_video_frames:u64,pub partial_video_frames:u64,
 pub video_complete_per_source_sec:Vec<u64>,pub audio_ontime_per_source_sec:Vec<u64>,
 pub max_audio_arrival_gap_ms:f64,
}
#[derive(Clone,Debug,Default)]
struct Frame{frags:u16,exact_mask:u16,ontime_mask:u16}
pub struct Receiver{
 profile:Profile,epoch:u64,seconds:u32,replay:Replay,stats:RxMetrics,
 age:[Vec<u64>;2],frames:Vec<Frame>,last_audio_arrival:Option<u64>,
}
impl Receiver{
 pub fn new(p:Profile,epoch:u64,seconds:u32)->Self{
  Self{profile:p,epoch,seconds,replay:Replay::new(),stats:RxMetrics{
   video_complete_per_source_sec:vec![0;seconds as usize],audio_ontime_per_source_sec:vec![0;seconds as usize],..Default::default()},
   age:[Vec::new(),Vec::new()],frames:vec![Frame::default();(seconds*30) as usize],last_audio_arrival:None}
 }
 pub fn record(&mut self,bytes:bytes::Bytes,now:u64){
  let p=match wire::parse(bytes,self.profile,self.epoch,self.seconds){Ok(x)=>x,Err(_)=>{self.stats.invalid+=1;return}};
  let k=p.kind.index();
  let age=now.saturating_sub(p.captured_us);
  let ontime=age<=if p.kind==Kind::Audio{wire::AUDIO_RX_US}else{wire::VIDEO_RX_US};
  // Validate video frame shape before accepting any fragment. The sequence
  // fence is independent of frame/chunk identity, so reject both categories.
  if p.kind==Kind::Video{
   let f=&self.frames[p.frame as usize];let bit=1u16<<p.frag;
   if (f.frags!=0&&f.frags!=p.frags){self.stats.invalid+=1;return}
   if f.exact_mask&bit!=0{self.stats.replay+=1;return}
  }
  let Some(reorder)=self.replay.accept(&p)else{self.stats.replay+=1;return};
  if reorder{self.stats.reordered[k]+=1;}
  self.stats.exact[k]+=1;self.stats.exact_body_bytes[k]+=p.body_len() as u64;
  self.age[k].push(age);
  if ontime{self.stats.ontime[k]+=1;self.stats.ontime_body_bytes[k]+=p.body_len() as u64;}
  else{self.stats.late[k]+=1;}
  let sec=((p.captured_us/1_000_000) as usize).min(self.seconds as usize-1);
  if p.kind==Kind::Audio{
   if ontime{self.stats.audio_ontime_per_source_sec[sec]+=1;}
   if let Some(last)=self.last_audio_arrival{
    self.stats.max_audio_arrival_gap_ms=self.stats.max_audio_arrival_gap_ms.max(now.saturating_sub(last) as f64/1000.0);
   }
   self.last_audio_arrival=Some(now);
  }else{
   let f=&mut self.frames[p.frame as usize];f.frags=p.frags;
   let bit=1u16<<p.frag;f.exact_mask|=bit;if ontime{f.ontime_mask|=bit;}
  }
 }
 pub fn feedback(&self)->Feedback{Feedback{audio_late:self.stats.late[0],audio_ontime:self.stats.ontime[0],video_ontime_bytes:self.stats.ontime_body_bytes[1]}}
 pub fn finish(&mut self)->RxMetrics{
  let mut out=self.stats.clone();
  for (i,f) in self.frames.iter().enumerate(){
   if f.frags==0{continue}let target=(1u16<<f.frags)-1;
   if f.exact_mask==target{out.exact_video_frames+=1;}else{out.partial_video_frames+=1;}
   if f.ontime_mask==target{out.complete_video_frames+=1;out.video_complete_per_source_sec[i/30]+=1;}
  }
  out.audio_age=ages(std::mem::take(&mut self.age[0]));out.video_age=ages(std::mem::take(&mut self.age[1]));out
 }
}
pub type SharedRx=Arc<Mutex<Receiver>>;
pub async fn receive(c:Connection,rx:SharedRx,origin:Instant,until:Instant){
 while let Ok(Ok(bytes))=timeout_at(until,c.read_datagram()).await{
  let now=origin.elapsed().as_micros() as u64;
  rx.lock().unwrap().record(bytes,now);
 }
}
#[cfg(test)]
mod tests{
 use super::*;use crate::wire::make;
 #[test]fn frame_completion_reorder_and_deadline(){
  let p=Profile::Pcm4416;let mut r=Receiver::new(p,1,1);
  let a=make(Kind::Video,p,1,0,0,0,2,0,1000);let b=make(Kind::Video,p,1,1,0,1,2,0,600);
  r.record(b.bytes,50_000);r.record(a.bytes,70_000);
  let late=make(Kind::Video,p,1,2,1,0,1,33_333,500);r.record(late.bytes,250_000);
  let stats=r.finish();assert_eq!(stats.complete_video_frames,1);assert_eq!(stats.exact_video_frames,2);
  assert_eq!(stats.reordered[1],1);assert_eq!(stats.late[1],1);
 }
}
