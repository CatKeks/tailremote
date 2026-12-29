// SPDX-License-Identifier: AGPL-3.0-or-later
//! HYB1 experimental application media envelope inside authenticated QUIC.
//! No custom cryptography, no unauthenticated service. Not an established
//! TailRemote release protocol. Packet payloads stay unchanged.
use anyhow::{bail,Result};use bytes::Bytes;
use crate::signal::{Rate,Mode,PCM_BYTES,PCM_FRAMES,OPUS_FRAMES,FEC_GROUP,capture_wall_us};
pub const HEADER:usize=48;
pub const MAX_BODY:usize=1000;
pub const MAX_SECONDS:u32=20;
pub const PLAYOUT_US:u64=150_000;
pub const VIDEO_RX_US:u64=200_000;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Kind{Pcm=1,Parity=2,Opus=3,Video=4}
impl Kind{pub fn index(self)->usize{self as usize-1}}
#[derive(Clone,Copy)]
pub struct Session{pub rate:Rate,pub mode:Mode,pub seconds:u32,pub drift_ppm:i32,pub epoch:u64}
impl Session{
 pub fn static_validate(&self)->Result<()>{
  if self.seconds==0||self.seconds>MAX_SECONDS||self.drift_ppm.abs()>300{bail!("session bounds")}Ok(())
 }
 pub fn count(&self,k:Kind)->u32{match k{Kind::Pcm=>self.rate.pcm_count(self.seconds),Kind::Parity=>self.rate.pcm_count(self.seconds)/FEC_GROUP,Kind::Opus=>self.seconds*100+1,Kind::Video=>self.seconds*30*13}}
 pub fn authorized(&self,k:Kind)->bool{match k{Kind::Pcm|Kind::Video=>true,Kind::Parity=>self.mode.fec(),Kind::Opus=>self.mode.bitrate()>0}}
 pub fn stamp(&self,k:Kind,seq:u32,frame:u32)->u64{match k{
  Kind::Pcm=>capture_wall_us(self.rate.pcm_end_us(seq),self.drift_ppm),
  Kind::Parity=>capture_wall_us(self.rate.pcm_end_us((seq+1)*FEC_GROUP-1),self.drift_ppm),
  Kind::Opus=>capture_wall_us(self.rate.shadow_ready_us(seq),self.drift_ppm),
  Kind::Video=>u64::from(frame)*1_000_000/30,
 }}
 pub fn sample_pos(&self,k:Kind,seq:u32,frame:u32)->u64{match k{
  Kind::Pcm=>u64::from(seq)*PCM_FRAMES as u64,
  Kind::Parity=>u64::from(seq)*u64::from(FEC_GROUP)*PCM_FRAMES as u64,
  Kind::Opus=>u64::from(seq)*OPUS_FRAMES as u64,
  Kind::Video=>u64::from(frame)*1_000_000/30,
 }}
}
#[derive(Clone,Debug)]
pub struct Packet{pub kind:Kind,pub seq:u32,pub frame:u32,pub frag:u16,pub frags:u16,pub capture_us:u64,pub data:Bytes}
impl Packet{
 pub fn body(&self)->&[u8]{&self.data[HEADER..]}
 pub fn expires_us(&self)->u64{self.capture_us.saturating_add(match self.kind{Kind::Pcm=>55_000,Kind::Parity|Kind::Opus=>60_000,Kind::Video=>70_000})}
}
pub fn make(s:Session,k:Kind,seq:u32,frame:u32,frag:u16,frags:u16,body:&[u8])->Packet{
 assert!(!body.is_empty()&&body.len()<=MAX_BODY);
 let mut d=vec![0u8;HEADER];d[..4].copy_from_slice(b"HYB1");d[4]=1;d[5]=k as u8;d[6]=s.rate as u8;d[7]=s.mode as u8;
 d[8..16].copy_from_slice(&s.epoch.to_le_bytes());d[16..20].copy_from_slice(&seq.to_le_bytes());d[20..24].copy_from_slice(&frame.to_le_bytes());
 d[24..32].copy_from_slice(&s.sample_pos(k,seq,frame).to_le_bytes());let capture_us=s.stamp(k,seq,frame);
 d[32..40].copy_from_slice(&capture_us.to_le_bytes());d[40..42].copy_from_slice(&frag.to_le_bytes());d[42..44].copy_from_slice(&frags.to_le_bytes());
 d[44..46].copy_from_slice(&(body.len() as u16).to_le_bytes());d.extend(body);
 Packet{kind:k,seq,frame,frag,frags,capture_us,data:d.into()}
}
pub fn parse(s:Session,d:Bytes)->Result<Packet>{
 if d.len()<=HEADER||d.len()>HEADER+MAX_BODY||&d[..4]!=b"HYB1"||d[4]!=1||d[6]!=s.rate as u8||d[7]!=s.mode as u8||
  u64::from_le_bytes(d[8..16].try_into()?)!=s.epoch||d[46]!=0||d[47]!=0{bail!("invalid media header")}
 let kind=match d[5]{1=>Kind::Pcm,2=>Kind::Parity,3=>Kind::Opus,4=>Kind::Video,_=>bail!("invalid media kind")};
 let seq=u32::from_le_bytes(d[16..20].try_into()?);let frame=u32::from_le_bytes(d[20..24].try_into()?);
 let pos=u64::from_le_bytes(d[24..32].try_into()?);let capture_us=u64::from_le_bytes(d[32..40].try_into()?);
 let frag=u16::from_le_bytes(d[40..42].try_into()?);let frags=u16::from_le_bytes(d[42..44].try_into()?);
 let len=u16::from_le_bytes(d[44..46].try_into()?) as usize;
 if !s.authorized(kind)||seq>=s.count(kind)||len!=d.len()-HEADER||pos!=s.sample_pos(kind,seq,frame)||
  capture_us!=s.stamp(kind,seq,frame){bail!("envelope profile/timeline/sequence mismatch")}
 if kind!=Kind::Video&&(frame!=seq||frag!=0||frags!=1){bail!("audio/group fragment")}
 match kind{
  Kind::Pcm|Kind::Parity if len!=PCM_BYTES=>bail!("PCM/parity length"),
  Kind::Opus if len>400||len==0=>bail!("Opus bound"),
  Kind::Video if frame>=s.seconds*30||frags==0||frags>13||frag>=frags||(frag+1<frags&&len!=MAX_BODY)=>bail!("video shape"),
  _=>{}
 }
 Ok(Packet{kind,seq,frame,frag,frags,capture_us,data:d})
}
pub fn video_bytes(seq:u32,n:usize)->Vec<u8>{(0..n).map(|i|(seq.wrapping_mul(173)^i as u32) as u8).collect()}
pub struct Seen{bits:[Vec<bool>;4],max:[Option<u32>;4]}
impl Seen{
 pub fn new(s:Session)->Self{Self{bits:std::array::from_fn(|i|vec![false;s.count([Kind::Pcm,Kind::Parity,Kind::Opus,Kind::Video][i]) as usize]),max:[None;4]}}
 pub fn check(&mut self,p:&Packet)->Option<bool>{
  let k=p.kind.index();let i=p.seq as usize;
  if i>=self.bits[k].len()||self.bits[k][i]{return None}
  self.bits[k][i]=true;let reordered=self.max[k].is_some_and(|x|p.seq<x);
  self.max[k]=Some(self.max[k].map_or(p.seq,|x|x.max(p.seq)));Some(reordered)
 }
}
#[cfg(test)]
mod tests{
 use super::*;
 #[test]fn validates_epoch_timeline_and_parity_authorization(){
  let s=Session{rate:Rate::R48000,mode:Mode::Fec,seconds:1,drift_ppm:0,epoch:7};
  let f=make(s,Kind::Parity,1,1,0,1,&[3;PCM_BYTES]);
  assert!(parse(s,f.data.clone()).is_ok());
  let mut t=s;t.epoch=8;assert!(parse(t,f.data.clone()).is_err());
  t=s;t.mode=Mode::Raw;assert!(parse(t,f.data).is_err());
  let p=make(s,Kind::Pcm,0,0,0,1,&[2;PCM_BYTES]);let mut d=p.data.to_vec();d[32]^=1;assert!(parse(s,d.into()).is_err());
 }
}
