// SPDX-License-Identifier: AGPL-3.0-or-later
//! Reliable control path never enters the bounded media scheduler. It shares
//! QUIC congestion and the simulated bottleneck, so RTT remains measured.
use anyhow::{bail,Result};
use quinn::{Connection,RecvStream,SendStream};
use rand::{RngCore,rngs::OsRng};
use serde::Serialize;
use std::sync::{Arc,Mutex};
use tokio::time::{Instant,Duration,sleep_until,timeout};
use crate::{receiver::{Age,ages,SharedRx},scheduler::Feedback,wire::Profile};
pub type SharedFeedback=Arc<Mutex<Feedback>>;
pub struct Streams{
 client_send:SendStream,client_recv:RecvStream,server_send:SendStream,server_recv:RecvStream,
 pub epoch:u64,
}
pub async fn negotiate(client:&Connection,server:&Connection,p:Profile,seconds:u32)->Result<Streams>{
 let mut hello=[0u8;16];hello[..4].copy_from_slice(b"QHLO");hello[4]=1;hello[5]=p as u8;hello[6]=1; // video allowed
 hello[8..12].copy_from_slice(&seconds.to_le_bytes());hello[12..16].copy_from_slice(&p.audio_count(seconds).to_le_bytes());
 let (mut cs,mut cr)=client.open_bi().await?;cs.set_priority(100)?;
 cs.write_all(&hello).await?;
 let (mut ss,mut sr)=server.accept_bi().await?;ss.set_priority(100)?;
 let mut got=[0u8;16];sr.read_exact(&mut got).await?;
 if got!=hello{bail!("profile/count/authorization mismatch")}
 let epoch=OsRng.next_u64();let mut ack=Vec::from(b"QOK!".as_slice());ack.extend(hello);ack.extend(epoch.to_le_bytes());
 ss.write_all(&ack).await?;let mut got=vec![0;ack.len()];cr.read_exact(&mut got).await?;
 if got!=ack{bail!("authenticated profile acknowledgement mismatch")}
 // Explicit fail-closed synthetic Start, never media before this handshake.
 if timeout(Duration::from_millis(150),client.read_datagram()).await.is_ok(){bail!("unexpected pre-Start datagram/result")}
 let mut start=Vec::from(b"PLAY".as_slice());start.extend(epoch.to_le_bytes());
 cs.write_all(&start).await?;let mut got=vec![0;start.len()];sr.read_exact(&mut got).await?;
 if got!=start{bail!("invalid explicit Start")}
 start[..4].copy_from_slice(b"GO!!");ss.write_all(&start).await?;
 cr.read_exact(&mut got).await?;if got!=start{bail!("Start acknowledgement mismatch")}
 Ok(Streams{client_send:cs,client_recv:cr,server_send:ss,server_recv:sr,epoch})
}
const PROBE_SIZE:usize=40;
#[derive(Clone,Debug,Default,Serialize)]
pub struct ControlStats{pub planned:u32,pub sent:u32,pub received:u32,pub invalid:u32,pub rtt:Age}
fn write_probe(seq:u32,stamp:u64,f:Feedback)->[u8;PROBE_SIZE]{
 let mut b=[0;PROBE_SIZE];b[0..4].copy_from_slice(&seq.to_le_bytes());b[8..16].copy_from_slice(&stamp.to_le_bytes());
 b[16..24].copy_from_slice(&f.audio_late.to_le_bytes());b[24..32].copy_from_slice(&f.audio_ontime.to_le_bytes());
 b[32..40].copy_from_slice(&f.video_ontime_bytes.to_le_bytes());b
}
fn parse_probe(b:&[u8;PROBE_SIZE])->Result<(u32,u64,Feedback)>{
 if b[4..8]!=[0;4]{bail!("invalid reliable probe")}
 Ok((u32::from_le_bytes(b[0..4].try_into()?),u64::from_le_bytes(b[8..16].try_into()?),
 Feedback{audio_late:u64::from_le_bytes(b[16..24].try_into()?),audio_ontime:u64::from_le_bytes(b[24..32].try_into()?),
 video_ontime_bytes:u64::from_le_bytes(b[32..40].try_into()?)}))
}
pub async fn probes(streams:Streams,origin:Instant,seconds:u32,profile:Profile,rx:SharedRx,feedback:SharedFeedback)->Result<ControlStats>{
 let Streams{client_send:mut client_send,client_recv:mut client_recv,server_send:mut server_send,server_recv:mut server_recv,epoch:_}=streams;
 let count=seconds*20;let max_audio=u64::from(profile.audio_count(seconds));
 let max_video=u64::from(seconds)*30*12500;
 let write=async{
  for i in 0..count{
   sleep_until(origin+Duration::from_millis(50*u64::from(i+1))).await;
   // Snapshot from actual media receiver; only transmitted echo feedback
   // reaches sender's rate controller, not an out-of-band shared counter.
   let f=rx.lock().unwrap().feedback();
   let data=write_probe(i,origin.elapsed().as_micros() as u64,f);
   client_send.write_all(&data).await?;
  }
  client_send.finish()?;Ok::<u32,anyhow::Error>(count)
 };
 let echo=async{
  let mut last=Feedback::default();
  for i in 0..count{
   let mut b=[0;PROBE_SIZE];server_recv.read_exact(&mut b).await?;
   let (seq,_stamp,f)=parse_probe(&b)?;
   if seq!=i||f.audio_late<last.audio_late||f.audio_ontime<last.audio_ontime||f.video_ontime_bytes<last.video_ontime_bytes||
    f.audio_late.saturating_add(f.audio_ontime)>max_audio||f.video_ontime_bytes>max_video{bail!("invalid feedback range/sequence")}
   last=f;*feedback.lock().unwrap()=f;server_send.write_all(&b).await?;
  }
  server_send.finish()?;Ok::<(),anyhow::Error>(())
 };
 let read=async{
  let mut s=ControlStats{planned:count,..Default::default()};let mut rtt=Vec::new();
  for i in 0..count{
   let mut b=[0;PROBE_SIZE];client_recv.read_exact(&mut b).await?;
   let (seq,stamp,_)=parse_probe(&b)?;let now=origin.elapsed().as_micros() as u64;
   if seq!=i||stamp>now{s.invalid+=1;continue}
   s.received+=1;rtt.push(now-stamp);
  }
  s.rtt=ages(rtt);Ok::<ControlStats,anyhow::Error>(s)
 };
 let (w,e,r)=tokio::try_join!(write,echo,read)?;
 let _=e;let mut s=r;s.sent=w;Ok(s)
}
