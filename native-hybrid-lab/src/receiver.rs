// SPDX-License-Identifier: AGPL-3.0-or-later
//! Live deadline playout. Loss repair uses only bytes actually received by
//! each block's deadline. No oracle-generated audio ever fills a missing
//! primary: reference signal is for integrity/error measurement only.
use anyhow::{bail,Result};use bytes::Bytes;use serde::Serialize;
use std::{collections::{BTreeMap,VecDeque},sync::{Arc,Mutex},time::Duration};
use tokio::time::{Instant,timeout_at,sleep_until};use quinn::Connection;
use crate::{signal::{self,Signal,PCM_FRAMES,PCM_BYTES,OPUS_FRAMES,OPUS_RATE,FEC_GROUP,lerp,decode_pcm},
 scheduler::Feedback,wire::{self,Packet,Kind,Session,PLAYOUT_US,VIDEO_RX_US},proxy::Blackout};
use tailremote_hybrid_pcm_lab::adapter::{self,Handle,AudioMeta,VideoMeta,Quality};
struct AdapterRx{
 handle:Handle,oracle:Option<Arc<Vec<Bytes>>>,video:BTreeMap<u32,Vec<Option<Arrival>>>,
 next_video:u32,gap:bool,missing:u64,assembled:u64,peak:usize,
}
#[derive(Clone,Debug,Default,Serialize)]
pub struct AdapterRxStats{pub missing_video:u64,pub assembled_video:u64,pub peak_frames:usize}
impl AdapterRx{
 fn exact_fragment(&self,p:&Packet)->bool{
  let Some(oracle)=self.oracle.as_ref()else{return true};
  let Some(au)=oracle.get(p.frame as usize)else{return false};
  let offset=p.frag as usize*wire::MAX_BODY;let end=(offset+wire::MAX_BODY).min(au.len());
  p.frags as usize==au.len().div_ceil(wire::MAX_BODY)&&offset<end&&&au[offset..end]==p.body()
 }
 fn record(&mut self,p:&Packet,a:Arrival){
  if p.frame<self.next_video||p.frame>=self.next_video+16{return}
  let frags=self.video.entry(p.frame).or_insert_with(||vec![None;p.frags as usize]);
  if let Some(slot)=frags.get_mut(p.frag as usize){*slot=Some(a);}
  self.peak=self.peak.max(self.video.len());
 }
 fn emit_due(&mut self,nominal_us:u64){
  let s=self.handle.meta();
  while u64::from(self.next_video)<s.total_video_frames{
   let capture=u64::from(self.next_video)*1_000_000/30;
   let deadline=capture+PLAYOUT_US;if deadline>nominal_us{break}
   let mut bytes=Vec::new();
   let complete=self.video.remove(&self.next_video).is_some_and(|frags|{
    for x in frags{let Some(a)=x.filter(|a|a.at<=deadline)else{return false};bytes.extend_from_slice(&a.body);}
    true
   });
   if complete{
    let m=VideoMeta::new(s,u64::from(self.next_video),capture,true,self.gap);
    self.assembled+=1;self.gap=self.handle.push_video(m,bytes)!=adapter::PushResult::Accepted;
   }else{self.missing+=1;self.gap=true;}
   self.next_video+=1;
  }
 }
}
const PCM_AHEAD:u32=160;const OPUS_AHEAD:u32=64;const DECODED_CAP:usize=8;
const PLC_MAX_FRAMES:u32=6; // at most 60ms decoder PLC, then bounded fade/mute
pub type Ledger=Arc<Mutex<Vec<Option<Bytes>>>>;
pub type SharedRx=Arc<Mutex<Receiver>>;
#[derive(Clone,Debug,Default,Serialize)]
pub struct Age{pub min_ms:f64,pub p50_ms:f64,pub p95_ms:f64,pub p99_ms:f64,pub max_ms:f64}
pub fn ages(mut v:Vec<u64>)->Age{
 if v.is_empty(){return Age::default()}v.sort_unstable();let at=|n:usize|v[((n*v.len()+99)/100).saturating_sub(1)] as f64/1000.0;
 Age{min_ms:v[0] as f64/1000.0,p50_ms:at(50),p95_ms:at(95),p99_ms:at(99),max_ms:at(100)}
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Cat{Direct=0,Fec=1,Opus=2,Plc=3,Fade=4,Muted=5}
impl Cat{fn valid(self)->bool{matches!(self,Self::Direct|Self::Fec|Self::Opus)}fn exact(self)->bool{matches!(self,Self::Direct|Self::Fec)}}
#[derive(Clone,Debug,Default)]
struct Arrival{body:Bytes,at:u64}
struct Decoded{seq:u32,pcm:Vec<i16>,actual:bool,plc_ok:bool}
#[derive(Clone,Debug,Default)]
struct Frame{frags:u16,exact_mask:u16,ontime_mask:u16}
#[derive(Clone,Debug,Default,Serialize)]
pub struct Recovery{pub blackout_start_ms:u64,pub blackout_duration_ms:u64,pub four_valid_blocks_after_end_ms:Option<f64>}
#[derive(Clone,Debug,Default,Serialize)]
pub struct RxStats{
 pub exact_received:[u64;4],pub body_bytes_received:[u64;4],pub reordered:[u64;4],pub late_pcm:u64,pub late_shadow:u64,
 pub invalid:u64,pub replay:u64,pub buffer_ahead_discard:[u64;3],pub peak_buffers:[usize;3],
 pub direct_blocks:u64,pub fec_exact_blocks:u64,pub opus_repair_blocks:u64,pub opus_plc_blocks:u64,pub fade_blocks:u64,pub muted_blocks:u64,
 pub sample_values:u64,pub sample_values_matching_source:u64,pub exact_valid_sample_values:u64,
 pub decoded_shadow_packets:u64,pub decoded_plc_packets:u64,pub shadow_after_plc_packets:u64,pub max_decode_us:u128,
 pub opus_repair_snr_db:Option<f64>,pub repair_boundary_max_step:i32,pub all_boundary_max_step:i32,
 pub longest_conceal_blocks:u64,pub longest_conceal_ms:f64,pub max_primary_arrival_gap_ms:f64,
 pub playout_age:Age,pub primary_arrival_age:Age,pub max_playout_schedule_late_ms:f64,
 pub video_complete:u64,pub video_exact_complete:u64,pub video_partial:u64,pub video_ontime_bytes:u64,
 pub video_complete_per_sec:Vec<u64>,pub playable_per_sec:Vec<u64>,pub exact_per_sec:Vec<u64>,pub opus_per_sec:Vec<u64>,pub concealed_per_sec:Vec<u64>,
 pub recovery:Vec<Recovery>,
}
pub struct Receiver{
 s:Session,signal:Option<Arc<Signal>>,ledger:Option<Ledger>,seen:wire::Seen,lookahead:u32,
 pcm:BTreeMap<u32,Arrival>,parity:BTreeMap<u32,Arrival>,opus:BTreeMap<u32,Arrival>,
 frames:Vec<Frame>,next_pcm:u32,next_opus:u32,decoder:Option<opus::Decoder>,decoded:VecDeque<Decoded>,plc_run:u32,
 last_output:[i16;2],last_cat:Cat,fade_left:usize,fade_anchor:[i16;2],conceal_run:u64,
 stats:RxStats,categories:Vec<Cat>,play_ages:Vec<u64>,arrive_ages:Vec<u64>,last_primary:Option<u64>,
 opus_energy:f64,opus_error:f64,adapter:Option<AdapterRx>,
}
impl Receiver{
 pub fn new(s:Session,signal:Arc<Signal>,ledger:Ledger,lookahead:u32)->Result<Self>{
  Self::construct(s,Some(signal),Some(ledger),lookahead)
 }
 pub fn new_network(s:Session,lookahead:u32)->Result<Self>{Self::construct(s,None,None,lookahead)}
 fn construct(s:Session,signal:Option<Arc<Signal>>,ledger:Option<Ledger>,lookahead:u32)->Result<Self>{
  Ok(Self{s,signal,ledger,seen:wire::Seen::new(s),lookahead,pcm:BTreeMap::new(),parity:BTreeMap::new(),opus:BTreeMap::new(),
   frames:vec![Frame::default();(s.seconds*30) as usize],next_pcm:0,next_opus:0,
   decoder:if s.mode.bitrate()>0{Some(signal::decoder()?)}else{None},decoded:VecDeque::new(),plc_run:0,
   last_output:[0;2],last_cat:Cat::Muted,fade_left:0,fade_anchor:[0;2],conceal_run:0,
   stats:RxStats{video_complete_per_sec:vec![0;s.seconds as usize],playable_per_sec:vec![0;s.seconds as usize],exact_per_sec:vec![0;s.seconds as usize],opus_per_sec:vec![0;s.seconds as usize],concealed_per_sec:vec![0;s.seconds as usize],..Default::default()},
   categories:Vec::new(),play_ages:Vec::new(),arrive_ages:Vec::new(),last_primary:None,opus_energy:0.0,opus_error:0.0,adapter:None})
 }
 pub fn attach_adapter(&mut self,handle:Handle,video:Arc<Vec<Bytes>>){
  self.adapter=Some(AdapterRx{handle,oracle:Some(video),video:BTreeMap::new(),next_video:0,gap:true,missing:0,assembled:0,peak:0});
 }
 pub fn attach_network_adapter(&mut self,handle:Handle){
  self.adapter=Some(AdapterRx{handle,oracle:None,video:BTreeMap::new(),next_video:0,gap:true,missing:0,assembled:0,peak:0});
 }
 pub fn adapter_stats(&self)->Option<AdapterRxStats>{self.adapter.as_ref().map(|a|AdapterRxStats{missing_video:a.missing,assembled_video:a.assembled,peak_frames:a.peak})}
 fn deadline(&self,seq:u32)->u64{self.s.rate.pcm_end_us(seq)+PLAYOUT_US}
 pub fn record(&mut self,bytes:Bytes,now:u64){
  let p=match wire::parse(self.s,bytes){Ok(x)=>x,Err(_)=>{self.stats.invalid+=1;return}};
  // Test oracle only: exact received bytes checked against actual source
  // generation. Production security is QUIC + authorized profile/stream.
  let exact=match p.kind{
   Kind::Pcm=>self.signal.as_ref().is_none_or(|x|p.body()==x.pcm(p.seq).as_slice()),
   Kind::Parity=>self.signal.as_ref().is_none_or(|x|p.body()==x.parity(p.seq).as_slice()),
   Kind::Opus=>self.ledger.as_ref().is_none_or(|l|l.lock().unwrap().get(p.seq as usize).and_then(|b|b.as_ref()).is_some_and(|b|b.as_ref()==p.body())),
   Kind::Video=>self.adapter.as_ref().map_or_else(||p.body()==wire::video_bytes(p.seq,p.body().len()).as_slice(),|a|a.exact_fragment(&p)),
  };
  if !exact{self.stats.invalid+=1;return}
  if p.kind==Kind::Video{
   let f=&self.frames[p.frame as usize];
   if f.frags!=0&&f.frags!=p.frags{self.stats.invalid+=1;return}
   if f.exact_mask&(1u16<<p.frag)!=0{self.stats.replay+=1;return}
  }
  let Some(reorder)=self.seen.check(&p)else{self.stats.replay+=1;return};
  let k=p.kind.index();if reorder{self.stats.reordered[k]+=1;}
  self.stats.exact_received[k]+=1;self.stats.body_bytes_received[k]+=p.body().len() as u64;
  let age=now.saturating_sub(p.capture_us);
  let a=Arrival{body:p.data.slice(wire::HEADER..),at:now};
  match p.kind{
   Kind::Pcm=>{
    self.arrive_ages.push(age);
    if let Some(last)=self.last_primary{self.stats.max_primary_arrival_gap_ms=self.stats.max_primary_arrival_gap_ms.max(now.saturating_sub(last) as f64/1000.0);}
    self.last_primary=Some(now);
    if now>self.deadline(p.seq)||p.seq<self.next_pcm{self.stats.late_pcm+=1;}
    // Retain already-played members of the current group only long enough
    // to XOR-repair an upcoming sibling; never resurrect a played block.
    if p.seq/FEC_GROUP<self.next_pcm/FEC_GROUP{return}
    if p.seq>self.next_pcm+PCM_AHEAD{self.stats.buffer_ahead_discard[0]+=1;return}
    self.pcm.insert(p.seq,a);self.stats.peak_buffers[0]=self.stats.peak_buffers[0].max(self.pcm.len());
   }
   Kind::Parity=>{
    if p.seq<self.next_pcm/FEC_GROUP{return}
    if p.seq>(self.next_pcm+PCM_AHEAD)/FEC_GROUP{self.stats.buffer_ahead_discard[1]+=1;return}
    self.parity.insert(p.seq,a);self.stats.peak_buffers[1]=self.stats.peak_buffers[1].max(self.parity.len());
   }
   Kind::Opus=>{
    if p.seq<self.next_opus{self.stats.late_shadow+=1;return}
    if p.seq>self.next_opus+OPUS_AHEAD{self.stats.buffer_ahead_discard[2]+=1;return}
    self.opus.insert(p.seq,a);self.stats.peak_buffers[2]=self.stats.peak_buffers[2].max(self.opus.len());
   }
   Kind::Video=>{
    let f=&mut self.frames[p.frame as usize];let bit=1u16<<p.frag;
    f.frags=p.frags;f.exact_mask|=bit;if age<=VIDEO_RX_US{f.ontime_mask|=bit;self.stats.video_ontime_bytes+=a.body.len() as u64;}
    if let Some(x)=self.adapter.as_mut(){x.record(&p,a);}
   }
  }
 }
 fn recover_fec(&self,seq:u32,deadline:u64)->Option<Vec<i16>>{
  let group=seq/FEC_GROUP;
  if !self.s.mode.fec()||(group+1)*FEC_GROUP>self.s.count(Kind::Pcm){return None}
  let parity=self.parity.get(&group).filter(|p|p.at<=deadline)?;
  let mut recovered=parity.body.to_vec();
  for j in group*FEC_GROUP..(group+1)*FEC_GROUP{
   if j==seq{continue}
   let sibling=self.pcm.get(&j).filter(|p|p.at<=deadline)?;
   for (a,b) in recovered.iter_mut().zip(sibling.body.iter()){*a^=*b;}
  }
  // The actual XOR bytes, not a reconstruction from the oracle.
  // An integrity mismatch is counted by the caller.
  decode_pcm(&recovered).ok()
 }
 fn decode_until(&mut self,required:u32,deadline:u64)->Result<()>{
  if self.decoder.is_none(){return Ok(())}
  while self.next_opus<=required{
   let candidate=self.opus.remove(&self.next_opus);
   if candidate.as_ref().is_some_and(|a|a.at>deadline){self.stats.late_shadow+=1;}
   let packet=candidate.filter(|a|a.at<=deadline);
   let actual=packet.is_some();if actual{
    if self.plc_run>0{self.stats.shadow_after_plc_packets+=1;}
    self.plc_run=0;self.stats.decoded_shadow_packets+=1;
   }else{self.plc_run+=1;self.stats.decoded_plc_packets+=1;}
   let t=std::time::Instant::now();
   let data=signal::shadow_decode(self.decoder.as_mut().unwrap(),packet.as_ref().map_or(&[] as &[u8],|a|a.body.as_ref()))?;
   self.stats.max_decode_us=self.stats.max_decode_us.max(t.elapsed().as_micros());
   self.decoded.push_back(Decoded{seq:self.next_opus,pcm:data,actual,plc_ok:self.plc_run<=PLC_MAX_FRAMES});
   self.next_opus+=1;
   if self.decoded.len()>DECODED_CAP{self.decoded.pop_front();}
  }
  Ok(())
 }
 fn shadow_sample(&self,index:u64,ch:usize)->Option<(i16,bool,bool)>{
  let dep=(index/OPUS_FRAMES as u64) as u32;let off=(index%OPUS_FRAMES as u64) as usize;
  let d=self.decoded.iter().find(|f|f.seq==dep)?;
  Some((d.pcm[off*2+ch],d.actual,d.plc_ok))
 }
 fn get_shadow(&self,seq:u32)->Option<(Vec<i16>,Cat)>{
  let mut v=Vec::with_capacity(PCM_FRAMES*2);let mut all_actual=true;let mut valid=true;
  let start=u64::from(seq)*PCM_FRAMES as u64;let den=u64::from(self.s.rate.hz());
  for i in 0..PCM_FRAMES{
   let num=(start+i as u64)*u64::from(OPUS_RATE);let q=num/den+u64::from(self.lookahead);let rem=num%den;
   for ch in 0..2{
    let (a,actual,ok)=self.shadow_sample(q,ch)?;all_actual&=actual;valid&=ok;
    if rem==0{v.push(a);}else{let (b,b_actual,b_ok)=self.shadow_sample(q+1,ch)?;all_actual&=b_actual;valid&=b_ok;v.push(lerp(a,b,rem,den));}
   }
  }
  if !valid{return None}
  Some((v,if all_actual{Cat::Opus}else{Cat::Plc}))
 }
 fn fade(&mut self)->(Vec<i16>,Cat){
  let total=self.s.rate.hz() as usize/200; // 5ms, bounded, then counted mute
  if !matches!(self.last_cat,Cat::Fade|Cat::Muted){self.fade_left=total;self.fade_anchor=self.last_output;}
  let mut v=Vec::with_capacity(PCM_FRAMES*2);let has_fade=self.fade_left>0;
  for _ in 0..PCM_FRAMES{
   let scale=self.fade_left;
   for ch in 0..2{v.push((i32::from(self.fade_anchor[ch])*scale as i32/total as i32) as i16);}
   self.fade_left=self.fade_left.saturating_sub(1);
  }
  (v,if has_fade{Cat::Fade}else{Cat::Muted})
 }
 fn declick_repair(&self,v:&mut [i16],cat:Cat,seq:u32,deadline:u64){
  // Never touch directly received or exactly XOR-recovered integer samples.
  if !matches!(cat,Cat::Opus|Cat::Plc){return}
  if self.last_cat!=cat{
   for i in 0..16{for ch in 0..2{v[i*2+ch]=lerp(self.last_output[ch],v[i*2+ch],(i+1) as u64,16);}}
  }
  // If the next primary is already timely, fade the end of the repair
  // toward its first sample. Never modify that next exact block itself.
  if let Some(next)=self.pcm.get(&(seq+1)).filter(|a|a.at<=deadline){
   for i in 0..16{for ch in 0..2{
    let first=i16::from_le_bytes([next.body[2*ch],next.body[2*ch+1]]);let j=(PCM_FRAMES-16+i)*2+ch;
    v[j]=lerp(v[j],first,(i+1) as u64,17);
   }}
  }
 }
 pub fn play_one(&mut self,now:u64)->Result<()>{
  let seq=self.next_pcm;if seq>=self.s.count(Kind::Pcm){bail!("playout beyond count")}
  let deadline=self.deadline(seq);
  if now<deadline{bail!("attempted early playout")}
  let last_source=u64::from(seq)*PCM_FRAMES as u64+(PCM_FRAMES-1) as u64;
  let num=last_source*u64::from(OPUS_RATE);let den=u64::from(self.s.rate.hz());
  let needed=num/den+u64::from(self.lookahead)+if num%den!=0{1}else{0};
  // Advance real stateful decoder even if this primary block is intact.
  // Only encoded packets received by this nominal deadline may decode.
  if self.decoder.is_some(){self.decode_until((needed/OPUS_FRAMES as u64) as u32,deadline)?;}
  let (mut output,cat)=if let Some(a)=self.pcm.get(&seq).filter(|a|a.at<=deadline){
   (decode_pcm(&a.body)?,Cat::Direct)
  }else if let Some(p)=self.recover_fec(seq,deadline){(p,Cat::Fec)}
  else if let Some(p)=self.get_shadow(seq){p}
  else{self.fade()};
  self.declick_repair(&mut output,cat,seq,deadline);
  let ref_pcm=self.signal.as_ref().map(|x|x.block(seq));
  if cat.exact()&&ref_pcm.as_ref().is_some_and(|x|output!=*x){bail!("purported bit-exact reconstruction differs")}
  let sec=((self.s.rate.pcm_end_us(seq)/1_000_000) as usize).min(self.s.seconds as usize-1);
  if cat.valid(){self.conceal_run=0;self.stats.playable_per_sec[sec]+=1;}
  else{self.conceal_run+=1;self.stats.concealed_per_sec[sec]+=1;self.stats.longest_conceal_blocks=self.stats.longest_conceal_blocks.max(self.conceal_run);}
  if cat.exact(){self.stats.exact_per_sec[sec]+=1;}if cat==Cat::Opus{self.stats.opus_per_sec[sec]+=1;}
  match cat{
   Cat::Direct=>self.stats.direct_blocks+=1,Cat::Fec=>self.stats.fec_exact_blocks+=1,Cat::Opus=>self.stats.opus_repair_blocks+=1,
   Cat::Plc=>self.stats.opus_plc_blocks+=1,Cat::Fade=>self.stats.fade_blocks+=1,Cat::Muted=>self.stats.muted_blocks+=1,
  }
  self.stats.sample_values+=output.len() as u64;
  if cat.exact(){self.stats.exact_valid_sample_values+=output.len() as u64;}
  if let Some(ref_pcm)=ref_pcm{for (a,b) in output.iter().zip(ref_pcm.iter()){
   if a==b{self.stats.sample_values_matching_source+=1;}
   if cat==Cat::Opus{let v=f64::from(*b);self.opus_energy+=v*v;let e=f64::from(*a)-v;self.opus_error+=e*e;}
  }}
  for ch in 0..2{
   let step=(i32::from(output[ch])-i32::from(self.last_output[ch])).abs();
   self.stats.all_boundary_max_step=self.stats.all_boundary_max_step.max(step);
   if !cat.exact()||!self.last_cat.exact(){self.stats.repair_boundary_max_step=self.stats.repair_boundary_max_step.max(step);}
   self.last_output[ch]=output[(PCM_FRAMES-1)*2+ch];
  }
  if let Some(a)=self.adapter.as_mut(){
   let quality=match cat{Cat::Direct=>Quality::Direct,Cat::Fec=>Quality::FecExact,Cat::Opus=>Quality::DecodedOpus,Cat::Plc=>Quality::OpusPlc,Cat::Fade=>Quality::Fade,Cat::Muted=>Quality::Muted};
   let meta=AudioMeta::new(a.handle.meta(),u64::from(seq),u64::from(seq)*PCM_FRAMES as u64,PCM_FRAMES as u32,self.s.stamp(Kind::Pcm,seq,seq),quality);
   let data=output.iter().flat_map(|x|x.to_le_bytes()).collect::<Vec<_>>();
   let _=a.handle.push_audio(meta,data);a.emit_due(deadline);
  }
  self.categories.push(cat);self.last_cat=cat;
  self.play_ages.push(now.saturating_sub(self.s.stamp(Kind::Pcm,seq,seq)));
  self.stats.max_playout_schedule_late_ms=self.stats.max_playout_schedule_late_ms.max(now.saturating_sub(deadline) as f64/1000.0);
  self.next_pcm+=1;
  let group=self.next_pcm/FEC_GROUP;
  self.pcm.retain(|i,_|*i/FEC_GROUP>=group);self.parity.retain(|i,_|*i>=group);
  Ok(())
 }
 pub fn feedback(&self)->Feedback{Feedback{late_pcm:self.stats.late_pcm,
  concealed:self.stats.opus_plc_blocks+self.stats.fade_blocks+self.stats.muted_blocks,
  playable:self.stats.direct_blocks+self.stats.fec_exact_blocks+self.stats.opus_repair_blocks,exact_pcm:self.stats.direct_blocks+self.stats.fec_exact_blocks,video_bytes:self.stats.video_ontime_bytes}}
 /// All nominal media deadlines have passed. Signal EOS to the callback
 /// worker now; the network may continue collecting late arrivals/stats.
 pub fn finish_playout(&mut self)->Result<()>{
  if self.next_pcm!=self.s.count(Kind::Pcm){bail!("playout count mismatch")}
  if let Some(a)=self.adapter.as_mut(){a.emit_due(u64::from(self.s.seconds)*1_000_000+PLAYOUT_US);}
  Ok(())
 }
 pub fn finish(&mut self,blackouts:[Blackout;2])->Result<RxStats>{
  self.finish_playout()?;
  let mut r=self.stats.clone();
  for (i,f) in self.frames.iter().enumerate(){if f.frags>0{
   let target=(1u16<<f.frags)-1;
   if f.exact_mask==target{r.video_exact_complete+=1;}else{r.video_partial+=1;}
   if f.ontime_mask==target{r.video_complete+=1;r.video_complete_per_sec[i/30]+=1;}
  }}
  r.playout_age=ages(std::mem::take(&mut self.play_ages));r.primary_arrival_age=ages(std::mem::take(&mut self.arrive_ages));
  if r.opus_repair_blocks>0&&self.signal.is_some(){r.opus_repair_snr_db=Some(signal::snr(self.opus_energy,self.opus_error));}
  r.longest_conceal_ms=r.longest_conceal_blocks as f64*PCM_FRAMES as f64*1000.0/f64::from(self.s.rate.hz());
  for w in blackouts.into_iter().filter(|w|w.duration_ms>0){
   let end=(w.start_ms+w.duration_ms)*1000;
   let first=self.categories.windows(4).enumerate().find(|(i,v)|self.deadline(*i as u32)>=end&&v.iter().all(|c|c.valid())).map(|(i,_)|(self.deadline(i as u32)-end) as f64/1000.0);
   r.recovery.push(Recovery{blackout_start_ms:w.start_ms,blackout_duration_ms:w.duration_ms,four_valid_blocks_after_end_ms:first});
  }
  Ok(r)
 }
}
pub async fn receive(c:Connection,rx:SharedRx,origin:Instant,until:Instant){
 while let Ok(Ok(bytes))=timeout_at(until,c.read_datagram()).await{rx.lock().unwrap().record(bytes,origin.elapsed().as_micros() as u64);}
}
pub async fn play(rx:SharedRx,s:Session,origin:Instant)->Result<()>{
 for i in 0..s.count(Kind::Pcm){
  let deadline=s.rate.pcm_end_us(i)+PLAYOUT_US;
  sleep_until(origin+Duration::from_micros(deadline)).await;
  rx.lock().unwrap().play_one(origin.elapsed().as_micros() as u64)?;
  if i%4==3{tokio::task::yield_now().await;}
 }
 Ok(())
}
#[cfg(test)]
mod tests{
 use super::*;use crate::{signal::{Mode,Rate,ShadowEncoder},wire::make};
 fn fixture(mode:Mode,lookahead:u32)->(Session,Arc<Signal>,Ledger,Receiver){
  let s=Session{rate:Rate::R48000,mode,seconds:1,drift_ppm:0,epoch:77};let a=Arc::new(Signal::new(s.rate,1));
  let l=Arc::new(Mutex::new(vec![None;s.count(Kind::Opus) as usize]));
  let r=Receiver::new(s,a.clone(),l.clone(),lookahead).unwrap();(s,a,l,r)
 }
 #[test]fn one_erasure_exact_two_missing_not_valid(){
  let (s,a,_,mut r)=fixture(Mode::Fec,0);
  for seq in [1,2,3]{r.record(make(s,Kind::Pcm,seq,seq,0,1,&a.pcm(seq)).data,30000);}
  r.record(make(s,Kind::Parity,0,0,0,1,&a.parity(0)).data,30000);
  r.play_one(152500).unwrap();assert_eq!(r.stats.fec_exact_blocks,1);assert_eq!(r.stats.exact_valid_sample_values,240);
  let (s,a,_,mut r)=fixture(Mode::Fec,0);
  for seq in [2,3]{r.record(make(s,Kind::Pcm,seq,seq,0,1,&a.pcm(seq)).data,30000);}
  r.record(make(s,Kind::Parity,0,0,0,1,&a.parity(0)).data,30000);
  r.play_one(152500).unwrap();assert_eq!(r.stats.fec_exact_blocks,0);assert_eq!(r.stats.muted_blocks,1);
 }
 #[test]fn actual_opus_repairs_but_not_bitperfect(){
  let mut e=ShadowEncoder::new(192000).unwrap();let (s,a,l,mut r)=fixture(Mode::Hybrid192,e.lookahead);
  let data=e.encode(&a,0).unwrap();l.lock().unwrap()[0]=Some(Bytes::from(data.clone()));
  r.record(make(s,Kind::Opus,0,0,0,1,&data).data,30000);
  r.play_one(152500).unwrap();assert_eq!(r.stats.opus_repair_blocks,1);assert_eq!(r.stats.exact_valid_sample_values,0);
 }
 #[test]fn late_primary_does_not_time_travel(){
  let (s,a,_,mut r)=fixture(Mode::Raw,0);r.record(make(s,Kind::Pcm,0,0,0,1,&a.pcm(0)).data,152501);
  r.play_one(152700).unwrap();assert_eq!(r.stats.direct_blocks,0);assert_eq!(r.stats.late_pcm,1);assert_eq!(r.stats.muted_blocks,1);
 }
}
