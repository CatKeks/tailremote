// SPDX-License-Identifier: AGPL-3.0-or-later
use anyhow::{bail,Result};use quinn::{Connection,RecvStream,SendStream};use rand::{RngCore,rngs::OsRng};
use serde::Serialize;use std::sync::{Arc,Mutex};use tokio::time::{Instant,Duration,sleep_until,timeout,timeout_at};
use crate::{receiver::{Age,ages,SharedRx},scheduler::Feedback,wire::{Session,Kind},signal::{PCM_FRAMES,FEC_GROUP,OPUS_FRAMES}};
pub type SharedFeedback=Arc<Mutex<Feedback>>;
pub struct Streams{cs:SendStream,cr:RecvStream,ss:SendStream,sr:RecvStream,pub epoch:u64}
pub async fn negotiate(client:&Connection,server:&Connection,s:Session,lookahead:u32)->Result<Streams>{
 let mut hello=[0u8;32];hello[..4].copy_from_slice(b"HYLO");hello[4]=2;hello[5]=s.rate as u8;hello[6]=s.mode as u8;hello[7]=1;
 hello[8..12].copy_from_slice(&s.seconds.to_le_bytes());hello[12..16].copy_from_slice(&s.drift_ppm.to_le_bytes());
 hello[16..20].copy_from_slice(&lookahead.to_le_bytes());hello[20..24].copy_from_slice(&(PCM_FRAMES as u32).to_le_bytes());
 hello[24..28].copy_from_slice(&FEC_GROUP.to_le_bytes());hello[28..32].copy_from_slice(&(OPUS_FRAMES as u32).to_le_bytes());
 let (mut cs,mut cr)=client.open_bi().await?;cs.set_priority(100)?;cs.write_all(&hello).await?;
 let (mut ss,mut sr)=server.accept_bi().await?;ss.set_priority(100)?;
 let mut got=[0u8;32];sr.read_exact(&mut got).await?;if got!=hello{bail!("profile/mode/timeline mismatch")}
 let epoch=OsRng.next_u64();let mut ack=Vec::from(b"HYOK".as_slice());ack.extend(hello);ack.extend(epoch.to_le_bytes());
 ss.write_all(&ack).await?;let mut got=vec![0;ack.len()];cr.read_exact(&mut got).await?;if got!=ack{bail!("negotiation mismatch")}
 if timeout(Duration::from_millis(150),client.read_datagram()).await.is_ok(){bail!("media before authorized Start")}
 let mut start=Vec::from(b"PLAY".as_slice());start.extend(epoch.to_le_bytes());
 cs.write_all(&start).await?;let mut got=vec![0;start.len()];sr.read_exact(&mut got).await?;if got!=start{bail!("bad Start")}
 start[..4].copy_from_slice(b"GO!!");ss.write_all(&start).await?;cr.read_exact(&mut got).await?;if got!=start{bail!("bad Start ack")}
 Ok(Streams{cs,cr,ss,sr,epoch})
}
const PROBE:usize=56;
#[derive(Clone,Debug,Default,Serialize)]
pub struct ControlStats{pub planned:u32,pub sent:u32,pub received:u32,pub invalid:u32,pub rtt:Age,pub errors:Vec<String>}
fn encode(seq:u32,at:u64,f:Feedback)->[u8;PROBE]{
 let mut v=[0;PROBE];v[..4].copy_from_slice(&seq.to_le_bytes());v[8..16].copy_from_slice(&at.to_le_bytes());
 v[16..24].copy_from_slice(&f.late_pcm.to_le_bytes());v[24..32].copy_from_slice(&f.concealed.to_le_bytes());
 v[32..40].copy_from_slice(&f.playable.to_le_bytes());v[40..48].copy_from_slice(&f.video_bytes.to_le_bytes());v[48..56].copy_from_slice(&f.exact_pcm.to_le_bytes());v
}
fn decode(v:&[u8;PROBE])->Result<(u32,u64,Feedback)>{
 if v[4..8]!=[0;4]{bail!("probe reserved bytes")}
 Ok((u32::from_le_bytes(v[..4].try_into()?),u64::from_le_bytes(v[8..16].try_into()?),
 Feedback{late_pcm:u64::from_le_bytes(v[16..24].try_into()?),concealed:u64::from_le_bytes(v[24..32].try_into()?),
 playable:u64::from_le_bytes(v[32..40].try_into()?),video_bytes:u64::from_le_bytes(v[40..48].try_into()?),exact_pcm:u64::from_le_bytes(v[48..56].try_into()?)}))
}
pub async fn probes(streams:Streams,origin:Instant,s:Session,rx:SharedRx,fb:SharedFeedback)->ControlStats{
 let Streams{mut cs,mut cr,mut ss,mut sr,epoch:_}=streams;let count=s.seconds*20;
 let end=origin+Duration::from_secs(u64::from(s.seconds)+5);
 let write=async{
  let mut sent=0;let mut error=None;
  for i in 0..count{
   sleep_until(origin+Duration::from_millis(50*u64::from(i+1))).await;
   let f=rx.lock().unwrap().feedback();let d=encode(i,origin.elapsed().as_micros() as u64,f);
   match timeout_at(end,cs.write_all(&d)).await{Ok(Ok(()))=>sent+=1,_=>{error=Some("control write deadline/error".to_string());break}}
  }
  let _=cs.finish();(sent,error)
 };
 let echo=async{
  let mut prior=Feedback::default();let mut error=None;let mut invalid=0u32;
  for i in 0..count{
   let mut b=[0;PROBE];if !matches!(timeout_at(end,sr.read_exact(&mut b)).await,Ok(Ok(()))){error=Some("control request deadline/error".into());break}
   let Ok((seq,_at,f))=decode(&b)else{invalid+=1;break};
   if seq!=i||f.late_pcm<prior.late_pcm||f.concealed<prior.concealed||f.playable<prior.playable||f.video_bytes<prior.video_bytes||f.exact_pcm<prior.exact_pcm||f.exact_pcm>f.playable||
    f.late_pcm>u64::from(s.count(Kind::Pcm))||f.concealed.saturating_add(f.playable)>u64::from(s.count(Kind::Pcm))||f.video_bytes>u64::from(s.seconds)*30*12500{
    invalid+=1;break
   }
   prior=f;*fb.lock().unwrap()=f;
   if !matches!(timeout_at(end,ss.write_all(&b)).await,Ok(Ok(()))){error=Some("control echo deadline/error".into());break}
  }
  let _=ss.finish();(invalid,error)
 };
 let read=async{
  let mut received=0;let mut invalid=0;let mut rtt=Vec::new();let mut error=None;
  for i in 0..count{
   let mut b=[0;PROBE];if !matches!(timeout_at(end,cr.read_exact(&mut b)).await,Ok(Ok(()))){error=Some("control reply deadline/error".into());break}
   let Ok((seq,at,_))=decode(&b)else{invalid+=1;break};
   let now=origin.elapsed().as_micros() as u64;if seq!=i||at>now{invalid+=1;continue}
   received+=1;rtt.push(now-at);
  }
  (received,invalid,ages(rtt),error)
 };
 let ((sent,write_err),(echo_bad,echo_err),(received,read_bad,rtt,read_err))=tokio::join!(write,echo,read);
 ControlStats{planned:count,sent,received,invalid:echo_bad+read_bad,rtt,errors:[write_err,echo_err,read_err].into_iter().flatten().collect()}
}
