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
 audio_cap:usize,protect_cap:usize,allow_forced_replace:bool,localhost_deadlines:bool,
 pub stats:TxStats,
}
impl Queue{
 pub fn new(video_bps:u64,guarded:bool)->Self{Self{audio:VecDeque::new(),parity:VecDeque::new(),shadow:VecDeque::new(),video:VecDeque::new(),
  credit:1000.0,last_credit:0,last_video:0,video_bps,guarded,primary_enabled:true,audio_cap:AUDIO_CAP,protect_cap:PROTECT_CAP,allow_forced_replace:true,localhost_deadlines:false,stats:TxStats::default()}}
 // Independent localhost proof uses more of the SAME 150ms receiver
 // playout deadline, since this path has no WAN transit budget. Require
 // <120ms sender residence for audio/repair (30ms left for arrival), and
 // <100ms for video. This handles independent-process OS descheduling, not
 // a claim to fix a 120ms outage or a general WAN configuration. Existing
 // comparator defaults (55/60/70ms expiry) are unchanged.
 pub fn strict_loopback_catchup(mut self)->Self{
  self.audio_cap=48;self.protect_cap=12;self.allow_forced_replace=false;self.localhost_deadlines=true;self
 }
 pub fn set_video(&mut self,bps:u64){self.video_bps=bps.clamp(VIDEO_FLOOR,VIDEO_MAX);}
 pub fn set_primary(&mut self,enabled:bool){self.primary_enabled=enabled;if !enabled{self.stats.budget_skipped[0]+=self.audio.len() as u64;self.audio.clear();}}
 pub fn enqueue_audio(&mut self,p:Packet,allow:bool){
  let k=p.kind.index();assert!(p.kind!=Kind::Video);
  self.stats.generated[k]+=1;self.stats.body_bytes_generated[k]+=p.body().len() as u64;
  if !allow{self.stats.budget_skipped[k]+=1;return}
  let (q,cap)=match p.kind{Kind::Pcm=>(&mut self.audio,self.audio_cap),Kind::Parity=>(&mut self.parity,self.protect_cap),Kind::Opus=>(&mut self.shadow,self.protect_cap),_=>unreachable!()};
  if q.len()>=cap{q.pop_front();self.stats.evicted[k]+=1;}q.push_back(p);self.stats.peak_queues[k]=self.stats.peak_queues[k].max(q.len());
 }
 pub fn enqueue_video(&mut self,p:Vec<Packet>){
  assert!(!p.is_empty()&&p.len()<=13&&p.iter().all(|v|v.kind==Kind::Video));
  self.stats.generated[3]+=p.len() as u64;self.stats.body_bytes_generated[3]+=p.iter().map(|x|x.body().len() as u64).sum::<u64>();
  if self.video.len()>=VIDEO_CAP{let f=self.video.pop_front().unwrap();self.stats.evicted[3]+=f.packets.len() as u64;self.stats.video_frames_evicted+=1;if f.started{self.stats.partial_frames_discarded+=1;}}
  self.video.push_back(Frame{packets:p.into(),started:false});self.stats.peak_queues[3]=self.stats.peak_queues[3].max(self.video.len());
 }
 fn expire_queue(q:&mut VecDeque<Packet>,now:u64,count:&mut u64,localhost:bool){
  while q.front().is_some_and(|p|now>if localhost{p.capture_us+120000}else{p.expires_us()}){q.pop_front();*count+=1;}
 }
 fn expire(&mut self,now:u64){
  Self::expire_queue(&mut self.audio,now,&mut self.stats.expired[0],self.localhost_deadlines);
  Self::expire_queue(&mut self.parity,now,&mut self.stats.expired[1],self.localhost_deadlines);
  Self::expire_queue(&mut self.shadow,now,&mut self.stats.expired[2],self.localhost_deadlines);
  while self.video.front().and_then(|f|f.packets.front()).is_some_and(|p|now>if self.localhost_deadlines{p.capture_us+100000}else{p.expires_us()}){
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
    if self.allow_forced_replace&&now.saturating_sub(p.capture_us)>=15_000{self.stats.forced_shadow_replace+=1;return self.shadow.pop_front()}
   }
  }
  let video_ready=self.video.front().and_then(|f|f.packets.front()).is_some_and(|p|self.credit>=p.body().len() as f64&&space>=p.data.len()+reserve);
  if video_ready&&now.saturating_sub(self.last_video)>=45_000{return Some(self.take_video(now,true))}
  if let Some(p)=self.audio.front(){
   if p.data.len()<=space{return self.audio.pop_front()}
   if self.allow_forced_replace&&now.saturating_sub(p.capture_us)>=15_000{self.stats.forced_pcm_replace+=1;return self.audio.pop_front()}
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
 // Explicit video-only scope revocation. Audio queues and admission remain untouched.
 pub fn discard_video(&mut self)->u64{
  let mut count=0;while let Some(f)=self.video.pop_front(){count+=f.packets.len() as u64;self.stats.video_frames_evicted+=1;if f.started{self.stats.partial_frames_discarded+=1;}}
  self.stats.evicted[Kind::Video.index()]+=count;count
 }
 pub fn empty(&self)->bool{self.audio.is_empty()&&self.parity.is_empty()&&self.shadow.is_empty()&&self.video.is_empty()}
}
#[derive(Clone,Copy,Debug,Default)]
pub struct Feedback{pub late_pcm:u64,pub concealed:u64,pub playable:u64,pub exact_pcm:u64,pub video_bytes:u64}
impl Feedback{pub fn played(self)->u64{self.concealed.saturating_add(self.playable)}}
#[derive(Clone,Copy,Debug,Default)]
pub struct AdmissionFeedback{
 // Monotone sender ledger: number intentionally admitted among PCM blocks
 // already played at the receiver, not the current transmitted count.
 pub next_seq:u32,pub total_admitted:u64,pub admitted_through_played:u64,
}
#[derive(Clone,Copy,Debug)]
pub struct PathFeedback{pub cwnd:u64,pub rtt_us:u64,pub lost:u64}
#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize)]
pub enum GuardPhase{Full,Fallback,Probe}
#[derive(Clone,Copy,Debug)]
struct EvalBase{played:u64,admitted:u64,exact:u64,conceal:u64,at:u64}
#[derive(Clone,Debug,Serialize)]
pub struct RateSample{pub at_us:u64,pub video_bps:u64,pub capacity_est_bps:u64,pub pcm_reserve_bps:u64,pub shadow_reserve_bps:u64,
 pub parity_reserve_bps:u64,pub parity_enabled:bool,pub primary_enabled:bool,pub primary_level:u8,pub phase:GuardPhase,pub overload:bool,
 pub loss_delta:u64,pub pressure_delta:u64,pub conceal_delta:u64,pub receiver_played:u64,pub receiver_exact:u64,
 pub admitted_through:u64,pub exact_admitted_ratio:Option<f64>}
pub struct Controller{
 rate:Rate,mode:Mode,pub video_bps:u64,pub parity_enabled:bool,pub primary_enabled:bool,pub primary_level:u8,
 pub phase:GuardPhase,stage_at:u64,stage_seq:u32,eval:Option<EvalBase>,bad_intervals:u32,healthy_intervals:u32,
 cooldown_us:u64,pub guard_switches:u64,pub fallback_intervals:u64,pub probe_intervals:u64,pub probe_failures:u64,pub full_recoveries:u64,
 last_lost:u64,last_pressure:u64,last_late:u64,last_conceal:u64,last_played:u64,last_exact:u64,last_played_admit:u64,last_total_admit:u64,
 pub samples:Vec<RateSample>,pub overloads:u64,
}
impl Controller{
 pub fn new(rate:Rate,mode:Mode)->Self{Self{rate,mode,video_bps:800000,parity_enabled:mode.fec()&&!mode.budgeted(),
   primary_enabled:true,primary_level:4,phase:GuardPhase::Full,stage_at:0,stage_seq:0,eval:None,bad_intervals:0,healthy_intervals:0,
   cooldown_us:750000,guard_switches:0,fallback_intervals:0,probe_intervals:0,probe_failures:0,full_recoveries:0,
   last_lost:0,last_pressure:0,last_late:0,last_conceal:0,last_played:0,last_exact:0,last_played_admit:0,last_total_admit:0,
   samples:Vec::new(),overloads:0}}
 /// Contiguous 4-packet groups. No splitting a PCM block or pretending
 /// skipped source samples are exact. 25/50/75% deterministic probe levels.
 pub fn should_admit(&self,seq:u32)->bool{
  !self.mode.guarded()||((seq/4)%4)<u32::from(self.primary_level)
 }
 fn transition(&mut self,phase:GuardPhase,level:u8,now:u64,next_seq:u32){
  if self.phase!=phase||self.primary_level!=level{self.guard_switches+=1;}
  self.phase=phase;self.primary_level=level;self.primary_enabled=level>0;
  self.stage_at=now;self.stage_seq=next_seq;self.eval=None;self.bad_intervals=0;self.healthy_intervals=0;
 }
 fn fallback(&mut self,now:u64,a:AdmissionFeedback,probe_failed:bool){
  if probe_failed{self.probe_failures+=1;self.cooldown_us=(self.cooldown_us*2).min(3_000_000);}
  else{self.cooldown_us=750_000;}
  self.transition(GuardPhase::Fallback,0,now,a.next_seq);
 }
 pub fn update(&mut self,now:u64,p:PathFeedback,f:Feedback,q:&TxStats,a:AdmissionFeedback){
  let cap=p.cwnd.saturating_mul(8).saturating_mul(760_000)/p.rtt_us.max(1000);
  let pcm=(PCM_BYTES+HEADER+64) as u64*8*u64::from(self.rate.hz())/PCM_FRAMES as u64+40000;
  let shadow=if self.mode.bitrate()>0{u64::from(self.mode.bitrate())+100*(HEADER+64) as u64*8}else{0};
  let parity=if self.mode.fec(){pcm/4}else{0};
  let pressure=q.evicted[0]+q.expired[0]+q.forced_pcm_replace;
  let dp=pressure.saturating_sub(self.last_pressure);let loss=p.lost.saturating_sub(self.last_lost);
  let late=f.late_pcm.saturating_sub(self.last_late);let conceal=f.concealed.saturating_sub(self.last_conceal);
  let played=f.played();let dplayed=played.saturating_sub(self.last_played);
  let dadmit=a.admitted_through_played.saturating_sub(self.last_played_admit);
  let deexact=f.exact_pcm.saturating_sub(self.last_exact);let intended=a.total_admitted.saturating_sub(self.last_total_admit);
  let ratio=(dadmit>=10).then(||deexact as f64/dadmit as f64);
  self.parity_enabled=self.mode.fec()&&(!self.mode.budgeted()||
   (cap>=pcm+shadow+parity+VIDEO_FLOOR+60000&&dp==0&&late==0));
  let parity_reserve=if self.parity_enabled{parity}else{0};
  if self.mode.guarded(){
   let pressure_bad=intended>=10&&dp*100>intended*12;
   let conceal_bad=dplayed>=20&&conceal*100>dplayed*7;
   let exact_bad=ratio.is_some_and(|r|r<0.88);
   // A delayed/stale receiver report can neither pass a probe nor qualify
   // fallback for promotion. The admission denominator corresponds to its
   // played-through sequence rather than a sender-time byte rate.
   let fresh=dplayed>=10;
   match self.phase{
    GuardPhase::Full=>{
     // Let QUIC finish startup. After that, sustained *observed* pressure
     // matters more than a single app-limited cwnd estimate.
     if now.saturating_sub(self.stage_at)>=500000{
      if pressure_bad||conceal_bad||exact_bad{self.bad_intervals+=1;}else{self.bad_intervals=0;}
      if self.bad_intervals>=2{self.fallback(now,a,false);}
     }
    }
    GuardPhase::Fallback=>{
     if fresh&&conceal*100<=dplayed.max(1)*10{
      self.healthy_intervals+=1;
     }else{self.healthy_intervals=0;}
     // App-limited cwnd is NOT a permanent veto: probe cheap groups once
     // shadow playback has recovered, irrespective of the cwnd estimate.
     if now.saturating_sub(self.stage_at)>=self.cooldown_us&&self.healthy_intervals>=2{
      self.transition(GuardPhase::Probe,1,now,a.next_seq);
     }
    }
    GuardPhase::Probe=>{
     if self.eval.is_none()&&played>=u64::from(self.stage_seq)&&fresh{
      self.eval=Some(EvalBase{played,admitted:a.admitted_through_played,exact:f.exact_pcm,conceal:f.concealed,at:now});
     }
     if let Some(b)=self.eval{
      let n=a.admitted_through_played.saturating_sub(b.admitted);
      let e=f.exact_pcm.saturating_sub(b.exact);
      let m=played.saturating_sub(b.played);let gap=f.concealed.saturating_sub(b.conceal);
      if fresh&&now.saturating_sub(self.stage_at)>=750000&&now.saturating_sub(b.at)>=250000&&n>=20&&m>=80{
       let good=e*100>=n*92&&gap*100<=m*7;
       if good{
        if self.primary_level<4{let level=self.primary_level+1;self.transition(GuardPhase::Probe,level,now,a.next_seq);}
        else{self.full_recoveries+=1;self.cooldown_us=750000;self.transition(GuardPhase::Full,4,now,a.next_seq);}
       }else{self.fallback(now,a,true);}
      }else if now.saturating_sub(self.stage_at)>1_500_000{
       // No indefinitely stuck evidence collection.
       self.fallback(now,a,true);
      }
     }else if now.saturating_sub(self.stage_at)>1_500_000{self.fallback(now,a,true);}
    }
   }
   if self.phase==GuardPhase::Fallback{self.fallback_intervals+=1;}
   if self.phase==GuardPhase::Probe{self.probe_intervals+=1;}
  }
  let pcm_active=pcm*u64::from(self.primary_level)/4;
  let spare=cap.saturating_sub(pcm_active+shadow+parity_reserve+60000);
  let ceiling=if self.mode.guarded(){match self.phase{GuardPhase::Probe=>500000,GuardPhase::Fallback=>1500000,GuardPhase::Full=>VIDEO_MAX}}else{VIDEO_MAX};
  let limit=spare.clamp(VIDEO_FLOOR,ceiling);
  let overloaded=spare<VIDEO_FLOOR||dp>0||late>0||!self.primary_enabled;
  if overloaded{self.overloads+=1;}
  if loss>=2||dp>0||late>0||conceal>0{self.video_bps=(self.video_bps*3/4).max(VIDEO_FLOOR).min(limit);}
  else if self.video_bps>limit{self.video_bps=limit;}else{self.video_bps=(self.video_bps+180000).min(limit);}
  self.last_lost=p.lost;self.last_pressure=pressure;self.last_late=f.late_pcm;self.last_conceal=f.concealed;
  self.last_played=played;self.last_exact=f.exact_pcm;self.last_played_admit=a.admitted_through_played;self.last_total_admit=a.total_admitted;
  self.samples.push(RateSample{at_us:now,video_bps:self.video_bps,capacity_est_bps:cap,pcm_reserve_bps:pcm_active,
   shadow_reserve_bps:shadow,parity_reserve_bps:parity_reserve,parity_enabled:self.parity_enabled,primary_enabled:self.primary_enabled,
   primary_level:self.primary_level,phase:self.phase,overload:overloaded,loss_delta:loss,pressure_delta:dp,conceal_delta:conceal,
   receiver_played:played,receiver_exact:f.exact_pcm,admitted_through:a.admitted_through_played,exact_admitted_ratio:ratio});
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
  c.update(250000,PathFeedback{cwnd:200000,rtt_us:100000,lost:0},Feedback::default(),&TxStats::default(),AdmissionFeedback::default());assert!(c.parity_enabled);
  c.update(500000,PathFeedback{cwnd:20000,rtt_us:100000,lost:5},Feedback::default(),&TxStats::default(),AdmissionFeedback::default());assert!(!c.parity_enabled);assert_eq!(c.video_bps,VIDEO_FLOOR);
 }
 #[test]fn guarded_hysteretic_probe_not_vetoed_by_cwnd(){
  let mut c=Controller::new(Rate::R48000,Mode::Guard128);let q=TxStats::default();
  let bad=PathFeedback{cwnd:15000,rtt_us:100000,lost:1};
  let fb=|played:u64,exact:u64,conceal:u64|Feedback{playable:played-conceal,exact_pcm:exact,concealed:conceal,..Default::default()};
  let ad=|next:u32,total:u64,through:u64|AdmissionFeedback{next_seq:next,total_admitted:total,admitted_through_played:through};
  c.update(250000,bad,fb(50,20,20),&q,ad(100,100,50));
  c.update(500000,bad,fb(150,80,40),&q,ad(200,200,150));assert!(c.primary_enabled);
  c.update(750000,bad,fb(250,140,60),&q,ad(300,300,250));assert_eq!(c.phase,GuardPhase::Fallback);
  c.update(1000000,bad,fb(350,140,60),&q,ad(400,300,300));assert_eq!(c.primary_level,0);
  c.update(1250000,bad,fb(450,140,60),&q,ad(500,300,300));assert_eq!(c.primary_level,0);
  c.update(1500000,bad,fb(550,140,60),&q,ad(600,300,300));assert_eq!(c.phase,GuardPhase::Probe);assert_eq!(c.primary_level,1);
  assert_eq!((0..16).filter(|i|c.should_admit(*i)).count(),4);
  // No received feedback = no promotion.
  c.update(1750000,bad,fb(550,140,60),&q,ad(700,325,300));assert_eq!(c.primary_level,1);
  c.update(2000000,bad,fb(750,178,60),&q,ad(800,350,338));
  c.update(2250000,bad,fb(850,203,60),&q,ad(900,375,363));assert_eq!(c.primary_level,2);
  let s=Session{rate:Rate::R48000,mode:Mode::Guard128,seconds:1,drift_ppm:0,epoch:1};let mut q=Queue::new(240000,true);
  q.enqueue_audio(make(s,Kind::Pcm,0,0,0,1,&[3;PCM_BYTES]),true);
  q.enqueue_audio(make(s,Kind::Opus,0,0,0,1,&[8;160]),true);
  assert_eq!(q.poll(10000,QUINN_BUFFER).unwrap().kind,Kind::Opus);
  q.set_primary(false);assert_eq!(q.stats.budget_skipped[0],1);
 }

}
