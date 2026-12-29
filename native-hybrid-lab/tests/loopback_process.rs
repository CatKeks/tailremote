// SPDX-License-Identifier: AGPL-3.0-or-later
#![cfg(feature="loopback")]
use tailremote_hybrid_pcm_lab::{adapter::{self,MediaSink,SessionMeta,AudioMeta,VideoMeta,SinkStatus},loopback::{DemoHandle,OwnerPolicy}};
use openh264::{decoder::Decoder,formats::YUVSource};
use std::{sync::{Arc,Mutex},time::{Instant,Duration},thread,path::PathBuf};
#[derive(Default)]struct Observed{audio:u64,decoded:u64,aus:u64,errors:u64}
// Renderer-like sink copies media synchronously; decoding is on its own
// bounded worker, so expensive decoder calls never delay audio dispatch.
struct TestSink{stats:Arc<Mutex<Observed>>,tx:Option<std::sync::mpsc::SyncSender<Vec<u8>>>,worker:Option<std::thread::JoinHandle<()>>,meta:SessionMeta}
impl TestSink{
 fn new(stats:Arc<Mutex<Observed>>,meta:SessionMeta)->Self{
  let (tx,rx)=std::sync::mpsc::sync_channel::<Vec<u8>>(16);let x=stats.clone();
  let worker=std::thread::spawn(move||{
   let mut decoder=Decoder::new().unwrap();
   while let Ok(au)=rx.recv(){
    let result=decoder.decode(&au);let mut s=x.lock().unwrap();
    match result{Ok(Some(y)) if y.dimensions()==(meta.width as usize,meta.height as usize)=>s.decoded+=1,Ok(None)=>{},_=>s.errors+=1}
   }
   let mut s=x.lock().unwrap();match decoder.flush_remaining(){Ok(x)=>s.decoded+=x.len() as u64,Err(_)=>s.errors+=1}
  });
  Self{stats,tx:Some(tx),worker:Some(worker),meta}
 }
}
impl MediaSink for TestSink{
 fn begin(&mut self,s:&SessionMeta)->SinkStatus{if s.epoch==self.meta.epoch{SinkStatus::Accepted}else{SinkStatus::Rejected}}
 fn audio(&mut self,m:&AudioMeta,d:&[u8])->SinkStatus{if d.len()!=m.frame_count as usize*4||m.epoch!=self.meta.epoch{return SinkStatus::Rejected}self.stats.lock().unwrap().audio+=u64::from(m.frame_count);SinkStatus::Accepted}
 fn video(&mut self,m:&VideoMeta,d:&[u8])->SinkStatus{
  if m.pts_us!=m.dts_us||m.epoch!=self.meta.epoch||d.len()<1000{return SinkStatus::Rejected}
  if self.tx.as_ref().unwrap().try_send(d.to_vec()).is_err(){return SinkStatus::Backpressure}
  self.stats.lock().unwrap().aus+=1;SinkStatus::Accepted
 }
 fn end(&mut self,_:&SessionMeta,_:u32)->SinkStatus{
  self.tx.take();if let Some(t)=self.worker.take(){if t.join().is_err(){return SinkStatus::Rejected}}
  SinkStatus::Accepted
 }
}
#[test]
fn separate_authenticated_processes_and_actual_fragmented_h264(){
 let host=PathBuf::from(env!("CARGO_BIN_EXE_tailremote-loopback-host"));
 let cases=[OwnerPolicy{sample_rate:48000,hybrid:false,seconds:3,impair:false},OwnerPolicy{sample_rate:44100,hybrid:true,seconds:6,impair:true}];
 let mut prior=None;
 for (i,p) in cases.into_iter().enumerate(){
  let mut h=DemoHandle::launch(host.clone(),p,(i+1) as u64,prior).unwrap();
  let until=Instant::now()+Duration::from_secs(16);let prepared=loop{
   if let Some(x)=h.try_ready(){break x.unwrap()}assert!(Instant::now()<until);thread::sleep(Duration::from_millis(10));};
  assert_ne!(prepared.host_pid,std::process::id());assert_eq!(prepared.policy,p);
  thread::sleep(Duration::from_millis(50));assert_eq!(h.status().audio_frames,0,"GO not yet authorized");
  let stats=Arc::new(Mutex::new(Observed::default()));let owned=stats.clone();
  h.authorize_ready(Box::new(move|meta|Box::new(TestSink::new(owned,meta)))).unwrap();
  thread::sleep(Duration::from_millis(400));h.request_keyframe();
  let until=Instant::now()+Duration::from_secs(u64::from(p.seconds)+12);let r=loop{
   if let Some(x)=h.result(){break x.unwrap()}assert!(Instant::now()<until);thread::sleep(Duration::from_millis(10));};
  h.stop();let x=stats.lock().unwrap();
  println!("{}",serde_json::json!({"independent_loopback":r,"decoded":x.decoded,"audio":x.audio,"errors":x.errors}));
  assert_eq!(x.errors,0);assert_eq!(x.aus,x.decoded);assert!(x.decoded>=8);assert_eq!(x.audio+(r.dispatch.queue_dropped_audio+r.dispatch.sink_rejected_audio)*120,prepared.session.total_audio_frames);
  assert!(r.host.max_fragments>=2&&r.host.video_fragments>r.host.video_aus&&r.child_exit_success&&r.host.keyframe_requests>0);
  assert!(r.closed_handle_rejected);if i>0{assert!(r.stale_epoch_rejected&&r.quality.quality_blocks[2]>0&&r.quality.quality_blocks[4]+r.quality.quality_blocks[5]>0);}
  else{assert!(r.exact_digest_match);}
  prior=Some((prepared.session.generation,prepared.session.epoch));
 }
}

