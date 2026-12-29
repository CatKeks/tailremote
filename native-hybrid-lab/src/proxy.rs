// SPDX-License-Identifier: AGPL-3.0-or-later
//! Two bounded loopback-only UDP directions manipulating ciphertext, never
//! parsing media. Models propagation/reorder, independent loss, finite
//! serialization bandwidth with 40 ms tail-drop queue and UDP/IP overhead.
use anyhow::{bail,Result};
use rand::{Rng,SeedableRng,rngs::StdRng};
use serde::Serialize;
use std::{cmp::Ordering,collections::BinaryHeap,net::SocketAddr,sync::{Arc,Mutex,atomic::{AtomicBool,AtomicU64,Ordering as AOrdering}},time::Duration};
use tokio::{net::UdpSocket,task::JoinHandle,time::{Instant,sleep_until}};
#[derive(Clone,Copy,Debug,Default,Serialize)]
pub struct Blackout{pub start_ms:u64,pub duration_ms:u64}
#[derive(Clone,Copy,Debug,Serialize)]
pub struct Transient{pub start_ms:u64,pub duration_ms:u64,pub capacity_bps:u64,pub loss_permille:u32}
#[derive(Clone,Copy,Debug,Serialize)]
pub struct Path{
 pub min_ms:u64,pub max_ms:u64,pub keep_order:bool,
 pub loss_permille:u32,pub capacity_bps:u64,pub blackouts:[Blackout;2],pub transient:Option<Transient>,
}
#[derive(Default)]
struct AtomicStats{
 received:AtomicU64,forwarded:AtomicU64,random_drop:AtomicU64,bottleneck_drop:AtomicU64,blackout_drop:AtomicU64,
 queue_overflow:AtomicU64,oversize:AtomicU64,unexpected:AtomicU64,send_error:AtomicU64,
 peak_pending:AtomicU64,peak_queue_us:AtomicU64,received_bytes:AtomicU64,forwarded_bytes:AtomicU64,
}
#[derive(Clone,Debug,Default,Serialize)]
pub struct Stats{
 pub received:u64,pub forwarded:u64,pub random_drop:u64,pub bottleneck_drop:u64,pub blackout_drop:u64,
 pub queue_overflow:u64,pub oversize:u64,pub unexpected:u64,pub send_error:u64,
 pub peak_pending:u64,pub peak_queue_us:u64,pub received_bytes:u64,pub forwarded_bytes:u64,
}
impl AtomicStats{fn snapshot(&self)->Stats{
 let read=|a:&AtomicU64|a.load(AOrdering::Relaxed);
 Stats{received:read(&self.received),forwarded:read(&self.forwarded),random_drop:read(&self.random_drop),
 bottleneck_drop:read(&self.bottleneck_drop),blackout_drop:read(&self.blackout_drop),queue_overflow:read(&self.queue_overflow),oversize:read(&self.oversize),
 unexpected:read(&self.unexpected),send_error:read(&self.send_error),peak_pending:read(&self.peak_pending),
 peak_queue_us:read(&self.peak_queue_us),received_bytes:read(&self.received_bytes),forwarded_bytes:read(&self.forwarded_bytes)}
}}
struct QueuedUdp{due:Instant,serial:u64,bytes:Vec<u8>}
impl PartialEq for QueuedUdp{fn eq(&self,o:&Self)->bool{self.due==o.due&&self.serial==o.serial}}
impl Eq for QueuedUdp{}
impl Ord for QueuedUdp{fn cmp(&self,o:&Self)->Ordering{o.due.cmp(&self.due).then_with(||o.serial.cmp(&self.serial))}}
impl PartialOrd for QueuedUdp{fn partial_cmp(&self,o:&Self)->Option<Ordering>{Some(self.cmp(o))}}
pub struct Proxy{front:SocketAddr,loss:Arc<AtomicBool>,origin:Arc<Mutex<Option<Instant>>>,s:[Arc<AtomicStats>;2],tasks:[JoinHandle<()>;2]}
impl Proxy{
 pub async fn new(client:SocketAddr,server:SocketAddr,path:Path)->Result<Self>{
  if !client.ip().is_loopback()||!server.ip().is_loopback()||path.max_ms<path.min_ms||path.max_ms>150||
    path.loss_permille>30||path.transient.is_some_and(|t|t.loss_permille>30||t.capacity_bps<1_000_000||t.capacity_bps>100_000_000||t.start_ms>20000||t.duration_ms>20000)||path.blackouts.iter().any(|w|w.duration_ms>1000||w.start_ms>20000)||path.capacity_bps<1_000_000||path.capacity_bps>100_000_000{bail!("unsafe loopback path")}
  let f=Arc::new(UdpSocket::bind("127.0.0.1:0").await?);let b=Arc::new(UdpSocket::bind("127.0.0.1:0").await?);
  let front=f.local_addr()?;let loss=Arc::new(AtomicBool::new(false));let origin=Arc::new(Mutex::new(None));
  let a=Arc::new(AtomicStats::default());let z=Arc::new(AtomicStats::default());
  let ta=tokio::spawn(direction(f.clone(),b.clone(),client,server,path,loss.clone(),origin.clone(),a.clone(),711));
  let tz=tokio::spawn(direction(b,f,server,client,path,loss.clone(),origin.clone(),z.clone(),1771));
  Ok(Self{front,loss,origin,s:[a,z],tasks:[ta,tz]})
 }
 pub fn front(&self)->SocketAddr{self.front}
 pub fn activate_loss(&self,origin:Instant){*self.origin.lock().unwrap()=Some(origin);self.loss.store(true,AOrdering::Relaxed);}
 pub fn stats(&self)->[Stats;2]{[self.s[0].snapshot(),self.s[1].snapshot()]}
}
impl Drop for Proxy{fn drop(&mut self){for t in &self.tasks{t.abort();}}}
async fn direction(input:Arc<UdpSocket>,output:Arc<UdpSocket>,expected:SocketAddr,dest:SocketAddr,
 p:Path,active:Arc<AtomicBool>,origin:Arc<Mutex<Option<Instant>>>,s:Arc<AtomicStats>,seed:u64){
 let mut heap=BinaryHeap::<QueuedUdp>::new();let mut buf=[0u8;2049];let mut rng=StdRng::seed_from_u64(seed);
 let mut next_depart=Instant::now();let mut last_due=next_depart;let mut serial=0u64;
 loop{
  while heap.peek().is_some_and(|x|x.due<=Instant::now()){
   let pkt=heap.pop().unwrap();
   // Total delivery gap on the encrypted link; exclude late queued packets
   // scheduled inside the blackout as well as sends during the blackout.
   let blackout=(*origin.lock().unwrap()).is_some_and(|o|{
    let due=pkt.due.saturating_duration_since(o).as_millis() as u64;
    let now=Instant::now().saturating_duration_since(o).as_millis() as u64;
    p.blackouts.iter().any(|b|b.duration_ms>0&&((due>=b.start_ms&&due<b.start_ms+b.duration_ms)||(now>=b.start_ms&&now<b.start_ms+b.duration_ms)))
   });
   if blackout{s.blackout_drop.fetch_add(1,AOrdering::Relaxed);continue}
   match output.send_to(&pkt.bytes,dest).await{
    Ok(n)=>{s.forwarded.fetch_add(1,AOrdering::Relaxed);s.forwarded_bytes.fetch_add(n as u64,AOrdering::Relaxed);}
    Err(_)=>{s.send_error.fetch_add(1,AOrdering::Relaxed);}
   }
  }
  let due=heap.peek().map_or_else(||Instant::now()+Duration::from_secs(60),|x|x.due);
  tokio::select!{
   biased;
   _=sleep_until(due),if !heap.is_empty()=>{},
   result=input.recv_from(&mut buf)=>{
    let Ok((n,peer))=result else{return};
    if peer!=expected{s.unexpected.fetch_add(1,AOrdering::Relaxed);continue}
    s.received.fetch_add(1,AOrdering::Relaxed);
    s.received_bytes.fetch_add(n as u64,AOrdering::Relaxed);
    if n>2048{s.oversize.fetch_add(1,AOrdering::Relaxed);continue}
    let now=Instant::now();let depart=next_depart.max(now);
    let elapsed=(*origin.lock().unwrap()).map(|o|now.saturating_duration_since(o).as_millis() as u64);
    let transient=p.transient.filter(|t|elapsed.is_some_and(|e|e>=t.start_ms&&e<t.start_ms+t.duration_ms));
    let capacity=transient.map_or(p.capacity_bps,|t|t.capacity_bps);
    let loss_permille=transient.map_or(p.loss_permille,|t|t.loss_permille);
    let queue_us=depart.saturating_duration_since(now).as_micros() as u64;
    if queue_us>40_000{s.bottleneck_drop.fetch_add(1,AOrdering::Relaxed);continue}
    s.peak_queue_us.fetch_max(queue_us,AOrdering::Relaxed);
    // 28 bytes IPv4+UDP estimated overhead, in addition to the actual encrypted QUIC UDP payload.
    let transmit_ns=((n as u64+28)*8*1_000_000_000+capacity-1)/capacity;
    next_depart=depart+Duration::from_nanos(transmit_ns);
    if active.load(AOrdering::Relaxed)&&loss_permille>0&&rng.gen_range(0..1000)<loss_permille{
     s.random_drop.fetch_add(1,AOrdering::Relaxed);continue
    }
    let mut at=next_depart+Duration::from_millis(rng.gen_range(p.min_ms..=p.max_ms));
    if p.keep_order&&at<=last_due{at=last_due+Duration::from_micros(1);}
    last_due=at;
    if heap.len()>=1024{s.queue_overflow.fetch_add(1,AOrdering::Relaxed);continue}
    serial+=1;heap.push(QueuedUdp{due:at,serial,bytes:buf[..n].to_vec()});
    s.peak_pending.fetch_max(heap.len() as u64,AOrdering::Relaxed);
   }
  }
 }
}
