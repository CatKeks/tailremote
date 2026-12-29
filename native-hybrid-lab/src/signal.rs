// SPDX-License-Identifier: AGPL-3.0-or-later
//! Artificial, non-musical chirp/noise test stimulus, never user audio.
use anyhow::{bail,Result};
use opus::{Encoder,Decoder,Channels,Application,Bitrate};
use serde::Serialize;
pub const PCM_FRAMES:usize=120;
pub const PCM_BYTES:usize=PCM_FRAMES*2*2;
pub const OPUS_FRAMES:usize=480;
pub const OPUS_RATE:u32=48000;
pub const FEC_GROUP:u32=4;
#[derive(Clone,Copy,Debug,Serialize,PartialEq,Eq)]
pub enum Rate{R48000=1,R44100=2}
impl Rate{
 pub fn hz(self)->u32{if self==Self::R48000{48000}else{44100}}
 pub fn pcm_count(self,seconds:u32)->u32{self.hz()*seconds/PCM_FRAMES as u32}
 pub fn pcm_end_us(self,seq:u32)->u64{(u64::from(seq)+1)*PCM_FRAMES as u64*1_000_000/u64::from(self.hz())}
 pub fn shadow_ready_us(self,seq:u32)->u64{(u64::from(seq)+1)*10_000+if self==Self::R44100{23}else{0}}
}
#[derive(Clone,Copy,Debug,Serialize,PartialEq,Eq)]
pub enum Mode{Raw=0,Fec=1,Shadow128=2,Shadow192=3,Shadow256=4,Hybrid128=5,Hybrid192=6,Hybrid256=7,Guard128=8,Guard192=9}
impl Mode{
 pub fn fec(self)->bool{matches!(self,Self::Fec|Self::Hybrid128|Self::Hybrid192|Self::Hybrid256)}
 pub fn bitrate(self)->u32{match self{Self::Shadow128|Self::Hybrid128|Self::Guard128=>128000,Self::Shadow192|Self::Hybrid192|Self::Guard192=>192000,Self::Shadow256|Self::Hybrid256=>256000,_=>0}}
 pub fn budgeted(self)->bool{self.fec()&&self.bitrate()>0}
 pub fn guarded(self)->bool{matches!(self,Self::Guard128|Self::Guard192)}
}
/// Map source media clock to shared lab wall clock. Positive capture ppm
/// means capture samples arrive earlier than receiver's nominal rate. This
/// is an explicit test fixture, NOT a production clock calibration algorithm.
pub fn capture_wall_us(nominal:u64,ppm:i32)->u64{
 let denom=(1_000_000i64+i64::from(ppm)) as u64;
 nominal*1_000_000/denom
}
pub fn lerp(a:i16,b:i16,rem:u64,den:u64)->i16 {
 let v=i64::from(a)*(den-rem) as i64+i64::from(b)*rem as i64;
 let q=if v>=0{(v+den as i64/2)/den as i64}else{(v-den as i64/2)/den as i64};
 q.clamp(i16::MIN as i64,i16::MAX as i64) as i16
}
pub struct Signal{pub rate:Rate,data:Vec<i16>}
impl Signal {
 pub fn new(rate:Rate,seconds:u32)->Self{
  let n=rate.hz() as usize*seconds as usize;let mut data=Vec::with_capacity(n*2);
  let mut rng=0x70b71a3du32;let mut noise=[0.0f64;2];
  for i in 0..n{
   let t=i as f64/f64::from(rate.hz());
   // Smooth amplitude-modulated chirps + low-passed pseudo-noise, separate
   // stereo channels. Measurement stimulus only, not a song or recording.
   let envelope=0.65+0.25*(std::f64::consts::TAU*0.37*t).sin();
   for ch in 0..2{
    rng^=rng<<13;rng^=rng>>17;rng^=rng<<5;
    let v=f64::from(rng)/f64::from(u32::MAX)*2.0-1.0;noise[ch]=noise[ch]*0.91+v*0.09;
    let phase=std::f64::consts::TAU*((197.0+79.0*ch as f64)*t+(17.0+5.0*ch as f64)*t*t);
    let wave=(phase.sin()*0.43+(phase*2.013).sin()*0.10+noise[ch]*0.20)*envelope;
    data.push((wave.clamp(-0.88,0.88)*32767.0).round() as i16);
   }
  }Self{rate,data}
 }
 pub fn sample(&self,pos:u64,ch:usize)->i16{self.data.get(pos as usize*2+ch).copied().unwrap_or(0)}
 pub fn block(&self,seq:u32)->Vec<i16>{
  let start=u64::from(seq)*PCM_FRAMES as u64;
  (0..PCM_FRAMES).flat_map(|i|[self.sample(start+i as u64,0),self.sample(start+i as u64,1)]).collect()
 }
 pub fn pcm(&self,seq:u32)->Vec<u8>{self.block(seq).iter().flat_map(|v|v.to_le_bytes()).collect()}
 pub fn parity(&self,group:u32)->Vec<u8>{
  let mut v=vec![0;PCM_BYTES];for i in 0..FEC_GROUP{for (a,b) in v.iter_mut().zip(self.pcm(group*FEC_GROUP+i)){*a^=b;}}v
 }
 /// Rational real linear interpolation 44.1→48 kHz, with one source sample
 /// lookahead. Test-only quality; good PCM path never resampled or altered.
 pub fn opus_input(&self,seq:u32)->Vec<i16>{
  let mut out=Vec::with_capacity(OPUS_FRAMES*2);
  for j in 0..OPUS_FRAMES{
   let pos=(u64::from(seq)*OPUS_FRAMES as u64+j as u64)*u64::from(self.rate.hz());
   let base=pos/u64::from(OPUS_RATE);let rem=pos%u64::from(OPUS_RATE);
   for ch in 0..2{out.push(lerp(self.sample(base,ch),self.sample(base+1,ch),rem,u64::from(OPUS_RATE)));}
  }out
 }
}
pub fn decode_pcm(d:&[u8])->Result<Vec<i16>>{
 if d.len()!=PCM_BYTES{bail!("PCM length")}Ok(d.chunks_exact(2).map(|p|i16::from_le_bytes([p[0],p[1]])).collect())
}
pub struct ShadowEncoder{encoder:Encoder,pub lookahead:u32,pub bitrate:u32}
impl ShadowEncoder{
 pub fn new(bitrate:u32)->Result<Self>{
  if ![128000,192000,256000].contains(&bitrate){bail!("unsupported shadow bitrate")}
  let mut e=Encoder::new(OPUS_RATE,Channels::Stereo,Application::LowDelay)?;
  e.set_bitrate(Bitrate::Bits(bitrate as i32))?;e.set_force_channels(Some(Channels::Stereo))?;
  e.set_vbr(false)?;e.set_dtx(false)?;e.set_inband_fec(false)?;
  let l=e.get_lookahead()?;
  if l<0||l as usize>=OPUS_FRAMES{bail!("unexpected codec lookahead")}
  Ok(Self{encoder:e,lookahead:l as u32,bitrate})
 }
 pub fn encode(&mut self,s:&Signal,seq:u32)->Result<Vec<u8>>{
  let mut out=vec![0u8;1000];
  let n=self.encoder.encode(&s.opus_input(seq),&mut out)?;
  if n==0||n>400{bail!("unexpected CBR 10-ms payload size")}
  out.truncate(n);Ok(out)
 }
}
pub fn decoder()->Result<Decoder>{Ok(Decoder::new(OPUS_RATE,Channels::Stereo)?)}
pub fn shadow_decode(d:&mut Decoder,packet:&[u8])->Result<Vec<i16>>{
 if !packet.is_empty()&&d.get_nb_samples(packet)?!=OPUS_FRAMES{bail!("unexpected Opus duration")}
 let mut v=vec![0i16;OPUS_FRAMES*2];
 if d.decode(packet,&mut v,false)?!=OPUS_FRAMES{bail!("unexpected decoded sample count")}Ok(v)
}
pub fn snr(signal:f64,error:f64)->f64{10.0*(signal.max(1.0)/error.max(1.0)).log10()}
#[derive(Serialize)]
pub struct CodecReport{pub rate:Rate,pub bitrate:u32,pub libopus:String,pub lookahead_samples_48k:u32,
 pub encoded_payload_bytes:u64,pub max_packet_bytes:usize,pub decoded_aligned_samples:u64,
 pub snr_db:f64,pub encode_max_us:u128,pub decode_max_us:u128,pub best_lag_samples:i32}
pub fn codec_probe(rate:Rate,bitrate:u32)->Result<CodecReport>{
 let s=Signal::new(rate,1);let mut enc=ShadowEncoder::new(bitrate)?;let mut d=decoder()?;
 let mut aligned=Vec::new();let mut total=0;let mut max_packet=0;let mut em=0;let mut dm=0;
 for i in 0..101{
  let t=std::time::Instant::now();let pkt=enc.encode(&s,i)?;em=em.max(t.elapsed().as_micros());
  total+=pkt.len() as u64;max_packet=max_packet.max(pkt.len());
  let t=std::time::Instant::now();aligned.extend(shadow_decode(&mut d,&pkt)?);dm=dm.max(t.elapsed().as_micros());
 }
 let sample=|pos:i64,ch:usize|->i16{
  if pos<0{return 0}
  let idx=pos as u64*u64::from(OPUS_RATE);
  let q=idx/u64::from(rate.hz())+u64::from(enc.lookahead);let rem=idx%u64::from(rate.hz());
  lerp(aligned.get(q as usize*2+ch).copied().unwrap_or(0),aligned.get((q as usize+1)*2+ch).copied().unwrap_or(0),rem,u64::from(rate.hz()))
 };
 let mut sig=0.0;let mut err=0.0;let mut best=f64::INFINITY;let mut best_lag=0;
 for lag in -12..=12{
  let mut e=0.0;
  for i in 100..rate.hz()-100{for ch in 0..2{
   let a=f64::from(s.sample(u64::from(i),ch));let b=f64::from(sample(i64::from(i)+i64::from(lag),ch));
   e+=(a-b)*(a-b);if lag==0{sig+=a*a;err+=(a-b)*(a-b);}
  }}
  if e<best{best=e;best_lag=lag;}
 }
 Ok(CodecReport{rate,bitrate,libopus:opus::version().into(),lookahead_samples_48k:enc.lookahead,
  encoded_payload_bytes:total,max_packet_bytes:max_packet,decoded_aligned_samples:u64::from(rate.hz())*2,
  snr_db:snr(sig,err),encode_max_us:em,decode_max_us:dm,best_lag_samples:best_lag})
}
#[cfg(test)]
mod tests{
 use super::*;
 #[test]fn xor_one_erasure_and_multiple(){
  let s=Signal::new(Rate::R48000,1);let mut p=s.parity(0);
  for i in [0,1,3]{for (a,b) in p.iter_mut().zip(s.pcm(i)){*a^=b;}}
  assert_eq!(p,s.pcm(2));
  assert_ne!(s.parity(0),s.pcm(2));
 }
 #[test]fn real_opus_aligned(){
  let x=codec_probe(Rate::R48000,192000).unwrap();assert!(x.lookahead_samples_48k>0);assert!(x.snr_db>10.0);
  assert!(x.best_lag_samples.abs()<=2);
 }
 #[test]fn rational_441_mapping_and_drift(){
  let x=codec_probe(Rate::R44100,128000).unwrap();assert!(x.snr_db>8.0);assert!(x.best_lag_samples.abs()<=2);
  assert_eq!(48000u64*44100/48000,44100);
  assert!((20_000_000-capture_wall_us(20_000_000,100)).abs_diff(2000)<=1);
 }
}
