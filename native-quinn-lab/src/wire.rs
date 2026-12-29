// SPDX-License-Identifier: AGPL-3.0-or-later
//! Experimental lab-only, bounded native media envelope. Not TailRemote's
//! existing PCM-v2 / TRAD wire. All payloads are artificial test bytes.
use anyhow::{bail,Result};
use bytes::Bytes;
use serde::Serialize;

pub const HEADER:usize=40;
pub const MAX_BODY:usize=1000;
pub const MAX_PACKETS:usize=16384;
pub const MAX_SECONDS:u32=8;
pub const AUDIO_SEND_US:u64=55_000;
pub const VIDEO_SEND_US:u64=70_000;
pub const AUDIO_RX_US:u64=150_000;
pub const VIDEO_RX_US:u64=200_000;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Kind{Audio=1,Video=2}
impl Kind{pub fn index(self)->usize{self as usize-1}}
#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize)]
pub enum Profile{Pcm4416=1,Pcm4824=2,LowRateFixture=3}
impl Profile{
 pub fn rate(self)->u64{match self{Self::Pcm4416=>44100,Self::Pcm4824=>48000,Self::LowRateFixture=>48000}}
 pub fn frames(self)->u64{match self{Self::LowRateFixture=>960,_=>120}}
 pub fn body(self)->usize{match self{Self::Pcm4416=>480,Self::Pcm4824=>720,Self::LowRateFixture=>640}}
 pub fn audio_count(self,seconds:u32)->u32{(self.rate()*u64::from(seconds)/self.frames()) as u32}
 pub fn stamp(self,seq:u32)->u64{(u64::from(seq)+1)*self.frames()*1_000_000/self.rate()}
 pub fn reserve_bps(self)->u64{((self.body()+HEADER+64) as u64)*8*self.rate()/self.frames()+40_000}
}
#[derive(Clone,Debug)]
pub struct Packet{
 pub kind:Kind, pub seq:u32, pub frame:u32, pub frag:u16, pub frags:u16,
 pub captured_us:u64, pub bytes:Bytes,
}
impl Packet{
 pub fn body_len(&self)->usize{self.bytes.len()-HEADER}
 pub fn expires_us(&self)->u64{self.captured_us.saturating_add(if self.kind==Kind::Audio{AUDIO_SEND_US}else{VIDEO_SEND_US})}
}
fn bytes_for(kind:Kind,profile:Profile,seq:u32,n:usize)->Vec<u8>{
 let mut d=Vec::with_capacity(n);
 for i in 0..n{
  // Noncryptographic artificial integer-pattern fixture. Not user audio.
  let mut x=seq.wrapping_mul(0x9e3779b1).wrapping_add((i as u32).wrapping_mul(0x85ebca6b))
   .wrapping_add((kind as u32)<<16).wrapping_add(profile as u32);
  x^=x>>13;x=x.wrapping_mul(0xc2b2ae35);x^=x>>16;d.push(x as u8);
 }
 d
}
pub fn make(kind:Kind,profile:Profile,epoch:u64,seq:u32,frame:u32,frag:u16,frags:u16,stamp:u64,n:usize)->Packet{
 assert!((1..=MAX_BODY).contains(&n));
 let mut d=vec![0;HEADER];d[0..4].copy_from_slice(b"TRQ1");
 d[4]=1;d[5]=kind as u8;d[6]=profile as u8;
 d[8..16].copy_from_slice(&epoch.to_le_bytes());d[16..20].copy_from_slice(&seq.to_le_bytes());
 d[20..24].copy_from_slice(&frame.to_le_bytes());d[24..26].copy_from_slice(&frag.to_le_bytes());
 d[26..28].copy_from_slice(&frags.to_le_bytes());d[28..36].copy_from_slice(&stamp.to_le_bytes());
 d[36..38].copy_from_slice(&(n as u16).to_le_bytes());d.extend(bytes_for(kind,profile,seq,n));
 Packet{kind,seq,frame,frag,frags,captured_us:stamp,bytes:Bytes::from(d)}
}
pub fn parse(d:Bytes,profile:Profile,epoch:u64,seconds:u32)->Result<Packet>{
 if d.len()<=HEADER||d.len()>HEADER+MAX_BODY||&d[..4]!=b"TRQ1"||d[4]!=1||d[6]!=profile as u8
  ||d[7]!=0||d[38]!=0||d[39]!=0||u64::from_le_bytes(d[8..16].try_into()?)!=epoch {bail!("invalid media header")}
 let kind=match d[5]{1=>Kind::Audio,2=>Kind::Video,_=>bail!("kind not authorized")};
 let seq=u32::from_le_bytes(d[16..20].try_into()?);let frame=u32::from_le_bytes(d[20..24].try_into()?);
 let frag=u16::from_le_bytes(d[24..26].try_into()?);let frags=u16::from_le_bytes(d[26..28].try_into()?);
 let stamp=u64::from_le_bytes(d[28..36].try_into()?);let n=u16::from_le_bytes(d[36..38].try_into()?) as usize;
 if seq as usize>=MAX_PACKETS||d.len()!=HEADER+n||n==0||n>MAX_BODY{bail!("media range")}
 match kind{
  Kind::Audio if seq>=profile.audio_count(seconds)||frame!=seq||frag!=0||frags!=1||stamp!=profile.stamp(seq)||n!=profile.body()=>bail!("audio profile/time mismatch"),
  Kind::Video if frame>=seconds*30||frags==0||frags>13||frag>=frags||stamp!=u64::from(frame)*1_000_000/30||
   (frag+1<frags&&n!=MAX_BODY)=>bail!("video fragment metadata mismatch"),
  _=>{}
 }
 if &d[HEADER..]!=bytes_for(kind,profile,seq,n).as_slice(){bail!("fixture payload mismatch")}
 Ok(Packet{kind,seq,frame,frag,frags,captured_us:stamp,bytes:d})
}
// Bounded session sequence-set is an application replay fence in addition to
// QUIC's authenticated encryption. Production needs per-stream generation and
// sliding window rather than resetting based on packets from the network.
pub struct Replay{seen:[Vec<bool>;2],highest:[Option<u32>;2]}
impl Replay{
 pub fn new()->Self{Self{seen:[vec![false;MAX_PACKETS],vec![false;MAX_PACKETS]],highest:[None,None]}}
 pub fn accept(&mut self,p:&Packet)->Option<bool>{
  let k=p.kind.index();let i=p.seq as usize;
  if i>=MAX_PACKETS||self.seen[k][i]{return None}
  self.seen[k][i]=true;
  let reordered=self.highest[k].is_some_and(|x|p.seq<x);
  self.highest[k]=Some(self.highest[k].map_or(p.seq,|x|x.max(p.seq)));Some(reordered)
 }
}
#[cfg(test)]
mod tests{
 use super::*;
 #[test]fn exact_audio_and_replay(){
  let p=Profile::Pcm4416;
  let f=make(Kind::Audio,p,9,12,12,0,1,p.stamp(12),p.body());
  let parsed=parse(f.bytes.clone(),p,9,5).unwrap();
  assert_eq!(parsed.bytes,f.bytes);assert_eq!(parsed.body_len(),480);
  assert!(parse(f.bytes.clone(),p,10,5).is_err());
  let mut bad=f.bytes.to_vec();bad[HEADER]^=1;assert!(parse(bad.into(),p,9,5).is_err());
  let mut r=Replay::new();assert_eq!(r.accept(&parsed),Some(false));assert_eq!(r.accept(&parsed),None);
  let prev=make(Kind::Audio,p,9,11,11,0,1,p.stamp(11),p.body());assert_eq!(r.accept(&prev),Some(true));
 }
 #[test]fn validates_24_bit_and_fixture_profiles(){
  for p in [Profile::Pcm4824,Profile::LowRateFixture]{let f=make(Kind::Audio,p,42,0,0,0,1,p.stamp(0),p.body());assert!(parse(f.bytes,p,42,1).is_ok());}
 }
 #[test]fn rejects_invalid_frame(){
  let p=Profile::Pcm4416;let f=make(Kind::Video,p,9,0,0,0,14,0,1000);assert!(parse(f.bytes,p,9,1).is_err());
 }
}
