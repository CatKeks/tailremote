// SPDX-License-Identifier: AGPL-3.0-or-later
use serde::Serialize;use std::collections::VecDeque;
use crate::{signal::{Mode,Rate,PCM_BYTES,PCM_FRAMES},wire::{Kind,Packet,HEADER}};
pub const QUINN_BUFFER:usize=6144; // reused verified Quinn auth config
const AUDIO_CAP:usize=8;
const PROTECT_CAP:usize=8;
const VIDEO_CAP:usize=2;
const VIDEO_FLOOR:u64=240000;
const VIDEO_MAX:u64=3_000_000;
#[derive(Clone,Debug,Default,Serialize)]
pub struct TxStats{
 pub generated:[u64;4],pub submitted:[u64;4],pub body_bytes_generated:[u64;4],pub body_bytes_submitted:[u64;4],
 pub evicted:[u64;4],pub expired:[u64;4],pub errors:[u64;4],pub budget_skipped:[u64;4],
 pub forced_pcm_replace:u64,pub forced_shadow_replace:u64,pub fair_video_picks:u64,pub video_frames_evicted:u64,pub video_frames_expired:u64,
 pub partial_frames_discarded:u64,pub peak_queues:[usize;4],pub max_wait_us:[u64;4],
}
struct Frame{packets:VecDeque<Packet>,started:bool}
pub struct Queue{
 audio:VecDeque<Packet>,parity:VecDeque<Packet>,shadow:VecDeque<Packet>,video:VecDeque<Frame>,
 credit:f64,last_credit:u64,last_video:u64,video_bps:u64,guarded:bool,primary_enabled:bool,
 pub stats:TxStats,
}
impl Queue{
 pub fn new(video_bps:u64,guarded:bool)->Self{Self{audio:VecDeque::new(),parity:VecDeque::new(),shadow:VecDeque::new(),video:VecDeque::new(),
  credit:1000.0,last_credit:0,last_video:0,video_bps,guarded,primary_enabled:true,stats:TxStats::default()}}
 pub fn set_video(&mut self,bps:u64){self.video_bps=bps.clamp(VIDEO_FLOOR,VIDEO_MAX);}
 pub fn set_primary(&mut self,enabled:bool){self.primary_enabled=enabled;if !enabled{self.stats.budget_skipped[0]+=self.audio.len() as u64;self.audio.clear();}}
 pub fn enqueue_audio(&mut self,p:Packet,allow:bool){
  let k=p.kind.index();assert!(p.kind!=Kind::Video);
  self.stats.generated[k]+=1;self.stats.body_bytes_generated[k]+=p.body().len() as u64;
  if !allow{self.stats.budget_skipped[k]+=1;return}
  let (q,cap)=match p.kind{Kind::Pcm=>(&mut self.audio,AUDIO_CAP),Kind::Parity=>(&mut self.parity,PROTECT_CAP),Kind::Opus=>(&mut self.shadow,PROTECT_CAP),_=>unreachable!()};
  if q.len()>=cap{q.pop_front();self.stats.evicted[k]+=1;}q.push_back(p);self.stats.peak_queues[k]=self.stats.peak_queues[k].max(q.len());
 }
 pub fn enqueue_video(&mut self,p:Vec<Packet>){
  assert!(!p.is_empty()&&p.len()<=13&&p.iter().all(|v|v.kind==Kind::Video));
  self.stats.generated[3]+=p.len() as u64;self.stats.body_bytes_generated[3]+=p.iter().map(|x|x.body().len() as u64).sum::<u64>();
  if self.video.len()>=VIDEO_CAP{let f=self.video.pop_front().unwrap();self.stats.evicted[3]+=f.packets.len() as u64;self.stats.video_frames_evicted+=1;if f.started{self.stats.partial_frames_discarded+=1;}}
  self.video.push_back(Frame{packets:p.into(),started:false});self.stats.peak_queues[3]=self.stats.peak_queues[3].max(self.video.len());
 }
 fn expire_queue(q:&mut VecDeque<Packet>,now:u64,count:&mut u64){
  while q.front().is_some_and(|p|now>p.expires_us()){q.pop_front();*count+=1;}
 }
 fn expire(&mut self,now:u64){
  Self::expire_queue(&mut self.audio,now,&mut self.stats.expired[0]);
  Self::expire_queue(&mut self.parity,now,&mut self.stats.expired[1]);
  Self::expire_queue(&mut self.shadow,now,&mut self.stats.expired[2]);
  while self.video.front().and_then(|f|f.packets.front()).is_some_and(|p|now>p.expires_us()){
   let f=self.video.pop_front().unwrap();self.stats.expired[3]+=f.packets.len() as u64;self.stats.video_frames_expired+=1;if f.started{self.stats.partial_frames_discarded+=1;}
  }
 }
 fn take_video(&mut self,now:u64,fair:bool)->Packet{
  let f=self.video.front_mut().unwrap();f.started=true;let p=f.packets.pop_front().unwrap();if f.packets.is_empty(){self.video.pop_front();}
  self.credit-=p.body().len() as f64;self.last_video=now;if fair{self.stats.fair_video_picks+=1;}p
 }
 /// Single non-RT worker. Secondary protection and video never force an
 /// eviction from Quinn. Only primary PCM may supersede old carrier data
 /// after 15ms wait. Reserve two PCM messages for PCM before secondary.
 pub fn poll(&mut self,now:u64,space:usize)->Option<Packet>{
  self.expire(now);
  self.credit=(self.credit+now.saturating_sub(self.last_credit) as f64*self.video_bps as f64/8_000_000.0).min(3000.0);self.last_credit=now;
  let reserve=if self.guarded&&!self.primary_enabled{2*(400+HEADER)}else{2*(PCM_BYTES+HEADER)};
  // In explicitly labelled Guard mode only, prioritize continuous cheap
  // stereo Opus as a survivability lane. Primary PCM admission is separately
  // disabled under measured pressure. No claim of bitperfect fallback.
  if self.guarded{
   if let Some(p)=self.shadow.front(){
    if p.data.len()<=space{return self.shadow.pop_front()}
    if now.saturating_sub(p.capture_us)>=15_000{self.stats.forced_shadow_replace+=1;return self.shadow.pop_front()}
   }
  }
  let video_ready=self.video.front().and_then(|f|f.packets.front()).is_some_and(|p|self.credit>=p.body().len() as f64&&space>=p.data.len()+reserve);
  if video_ready&&now.saturating_sub(self.last_video)>=45_000{return Some(self.take_video(now,true))}
  if let Some(p)=self.audio.front(){
   if p.data.len()<=space{return self.audio.pop_front()}
   if now.saturating_sub(p.capture_us)>=15_000{self.stats.forced_pcm_replace+=1;return self.audio.pop_front()}
  }
  // Prefer inexpensive stateful shadow over parity only when primary PCM
  // has an opportunity and buffer reserve is intact; parity is single-erasure.
  if self.shadow.front().is_some_and(|p|space>=p.data.len()+reserve){return self.shadow.pop_front()}
  if self.parity.front().is_some_and(|p|space>=p.data.len()+reserve){return self.parity.pop_front()}
  if video_ready{return Some(self.take_video(now,false))}
  None
 }
 pub fn account(&mut self,p:&Packet,now:u64,ok:bool){
  let k=p.kind.index();self.stats.max_wait_us[k]=self.stats.max_wait_us[k].max(now.saturating_sub(p.capture_us));
  if ok{self.stats.submitted[k]+=1;self.stats.body_bytes_submitted[k]+=p.body().len() as u64;}else{self.stats.errors[k]+=1;}
 }
 pub fn empty(&self)->bool{self.audio.is_empty()&&self.parity.is_empty()&&self.shadow.is_empty()&&self.video.is_empty()}
}
#[derive(Clone,Copy,Debug,Default)]
pub struct Feedback{pub late_pcm:u64,pub concealed:u64,pub playable:u64,pub video_bytes:u64}
#[derive(Clone,Copy,Debug)]
pub struct PathFeedback{pub cwnd:u64,pub rtt_us:u64,pub lost:u64}
#[derive(Clone,Debug,Serialize)]
pub struct RateSample{pub at_us:u64,pub video_bps:u64,pub capacity_est_bps:u64,pub pcm_reserve_bps:u64,pub shadow_reserve_bps:u64,
 pub parity_reserve_bps:u64,pub parity_enabled:bool,pub primary_enabled:bool,pub overload:bool,pub loss_delta:u64,pub pressure_delta:u64,pub conceal_delta:u64}
pub struct Controller{
 rate:Rate,mode:Mode,pub video_bps:u64,pub parity_enabled:bool,pub primary_enabled:bool,
 guard_disabled_at:u64,guard_low:u32,guard_good:u32,pub guard_switches:u64,pub fallback_intervals:u64,last_lost:u64,last_pressure:u64,last_late:u64,last_conceal:u64,
 pub samples:Vec<RateSample>,pub overloads:u64,
}
impl Controller{
 pub fn new(rate:Rate,mode:Mode)->Self{Self{rate,mode,video_bps:800000,parity_enabled:mode.fec()&&!mode.budgeted(),primary_enabled:true,guard_disabled_at:0,guard_low:0,guard_good:0,guard_switches:0,fallback_intervals:0,
   last_lost:0,last_pressure:0,last_late:0,last_conceal:0,samples:Vec::new(),overloads:0}}
 pub fn update(&mut self,now:u64,p:PathFeedback,f:Feedback,q:&TxStats){
  let cap=p.cwnd.saturating_mul(8).saturating_mul(760_000)/p.rtt_us.max(1000);
  let pcm=(PCM_BYTES+HEADER+64) as u64*8*u64::from(self.rate.hz())/PCM_FRAMES as u64+40000;
  let shadow=if self.mode.bitrate()>0{u64::from(self.mode.bitrate())+100*(HEADER+64) as u64*8}else{0};
  let parity=if self.mode.fec(){pcm/4}else{0};
  let pressure=q.evicted[0]+q.expired[0]+q.forced_pcm_replace;
  let dp=pressure.saturating_sub(self.last_pressure);let loss=p.lost.saturating_sub(self.last_lost);
  let late=f.late_pcm.saturating_sub(self.last_late);let conceal=f.concealed.saturating_sub(self.last_conceal);
  // Fixed FEC-only comparator requests group parity. Hybrid is opportunistic:
  // reserve shadow continuity and video floor; avoid spending parity budget
  // on a path already showing primary queue pressure.
  self.parity_enabled=self.mode.fec()&&(!self.mode.budgeted()||
   (cap>=pcm+shadow+parity+VIDEO_FLOOR+60000&&dp==0&&late==0));
  let parity_reserve=if self.parity_enabled{parity}else{0};
  if self.mode.guarded(){
   let required=pcm+shadow+VIDEO_FLOOR+60000;
   if self.primary_enabled{
    if cap<required{self.guard_low+=1;}else{self.guard_low=0;}
    if dp>0||late>0||conceal>0||self.guard_low>=2{
     self.primary_enabled=false;self.guard_disabled_at=now;self.guard_good=0;self.guard_switches+=1;
    }
   }else{
    if cap>=required*115/100&&loss<2&&late==0&&conceal==0{self.guard_good+=1;}else{self.guard_good=0;}
    if now.saturating_sub(self.guard_disabled_at)>=750000&&self.guard_good>=3{
     self.primary_enabled=true;self.guard_low=0;self.guard_good=0;self.guard_switches+=1;
    }
   }
   if !self.primary_enabled{self.fallback_intervals+=1;}
  }
  let pcm_active=if self.primary_enabled{pcm}else{0};
  let spare=cap.saturating_sub(pcm_active+shadow+parity_reserve+60000);
  let ceiling=if self.mode.guarded()&&!self.primary_enabled{1_500_000}else{VIDEO_MAX};
  let limit=spare.clamp(VIDEO_FLOOR,ceiling);
  let overloaded=spare<VIDEO_FLOOR||dp>0||late>0||!self.primary_enabled;
  if overloaded{self.overloads+=1;}
  if loss>=2||dp>0||late>0||conceal>0{self.video_bps=(self.video_bps*3/4).max(VIDEO_FLOOR).min(limit);}
  else if self.video_bps>limit{self.video_bps=limit;}else{self.video_bps=(self.video_bps+180000).min(limit);}
  self.last_lost=p.lost;self.last_pressure=pressure;self.last_late=f.late_pcm;self.last_conceal=f.concealed;
  self.samples.push(RateSample{at_us:now,video_bps:self.video_bps,capacity_est_bps:cap,pcm_reserve_bps:pcm_active,
   shadow_reserve_bps:shadow,parity_reserve_bps:parity_reserve,parity_enabled:self.parity_enabled,primary_enabled:self.primary_enabled,overload:overloaded,
   loss_delta:loss,pressure_delta:dp,conceal_delta:conceal});
 }
}
#[cfg(test)]
mod tests{
 use super::*;use crate::wire::{make,Session};
 #[test]fn protection_cannot_evict_primary(){
  let s=Session{rate:Rate::R48000,mode:Mode::Hybrid128,seconds:1,drift_ppm:0,epoch:1};let mut q=Queue::new(240000,false);
  let a=make(s,Kind::Pcm,0,0,0,1,&[3;PCM_BYTES]);
  let f=make(s,Kind::Parity,0,0,0,1,&[8;PCM_BYTES]);
  q.enqueue_audio(f,true);q.enqueue_audio(a,true);
  assert_eq!(q.poll(10000,QUINN_BUFFER).unwrap().kind,Kind::Pcm);
  assert!(q.poll(10000,530).is_none());
  assert_eq!(q.poll(10000,QUINN_BUFFER).unwrap().kind,Kind::Parity);
 }
 #[test]fn hybrid_parity_opportunistic(){
  let mut c=Controller::new(Rate::R48000,Mode::Hybrid192);assert!(!c.parity_enabled);
  c.update(250000,PathFeedback{cwnd:200000,rtt_us:100000,lost:0},Feedback::default(),&TxStats::default());assert!(c.parity_enabled);
  c.update(500000,PathFeedback{cwnd:20000,rtt_us:100000,lost:5},Feedback::default(),&TxStats::default());assert!(!c.parity_enabled);assert_eq!(c.video_bps,VIDEO_FLOOR);
 }
 #[test]fn guarded_explicit_fallback_and_shadow_priority(){
  let mut c=Controller::new(Rate::R48000,Mode::Guard128);let q=TxStats::default();
  let bad=PathFeedback{cwnd:15000,rtt_us:100000,lost:1};
  c.update(250000,bad,Feedback::default(),&q);assert!(c.primary_enabled);
  c.update(500000,bad,Feedback::default(),&q);assert!(!c.primary_enabled);
  let high=PathFeedback{cwnd:200000,rtt_us:100000,lost:1};
  for at in [750000,1000000,1250000]{c.update(at,high,Feedback::default(),&q);}
  assert!(c.primary_enabled);assert_eq!(c.guard_switches,2);
  let s=Session{rate:Rate::R48000,mode:Mode::Guard128,seconds:1,drift_ppm:0,epoch:1};let mut q=Queue::new(240000,true);
  q.enqueue_audio(make(s,Kind::Pcm,0,0,0,1,&[3;PCM_BYTES]),true);
  q.enqueue_audio(make(s,Kind::Opus,0,0,0,1,&[8;160]),true);
  assert_eq!(q.poll(10000,QUINN_BUFFER).unwrap().kind,Kind::Opus);
  q.set_primary(false);assert_eq!(q.stats.budget_skipped[0],1);
 }

}
