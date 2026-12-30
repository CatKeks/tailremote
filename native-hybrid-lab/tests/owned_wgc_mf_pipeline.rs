// SPDX-License-Identifier: AGPL-3.0-or-later
#![cfg(all(windows,feature="loopback"))]
use tailremote_hybrid_pcm_lab::{adapter::{MediaSink,SessionMeta,AudioMeta,VideoMeta,SinkStatus},loopback::{DemoHandle,OwnerPolicy}};
use openh264::{decoder::Decoder,formats::YUVSource};
use std::{sync::{Arc,Mutex},time::{Instant,Duration},thread,path::PathBuf};
#[derive(Default)]struct Observed{audio:u64,decoded:u64,aus:u64,errors:u64,patterns:u32,max_video_pts:i64}
fn classify(y:&impl YUVSource)->u32{
 if y.dimensions()!=(320,240){return 0}
 let colors=[[(240i32,25i32,40i32),(22,220,40),(35,45,230),(238,220,30)],
             [(20,215,220),(230,25,220),(225,225,225),(230,105,20)]];
 let strides=y.strides();
 for (p,pattern) in colors.iter().enumerate(){
  let mut good=true;
  for (i,&(r,g,b)) in pattern.iter().enumerate(){
   let x=if i%2==0{80}else{240};let yy=if i<2{60}else{180};
   let wanted=[((66*r+129*g+25*b+128)>>8)+16,((-38*r-74*g+112*b+128)>>8)+128,((112*r-94*g-18*b+128)>>8)+128];
   let got=[i32::from(y.y()[yy*strides.0+x]),i32::from(y.u()[(yy/2)*strides.1+x/2]),i32::from(y.v()[(yy/2)*strides.2+x/2])];
   good&=(0..3).all(|c|(got[c]-wanted[c]).abs()<=25);
  }
  if good{return 1u32<<p}
 }
 0
}
fn inspect(stats:&Arc<Mutex<Observed>>,y:&impl YUVSource){
 let pattern=classify(y);let mut s=stats.lock().unwrap();
 if pattern!=0{s.decoded+=1;s.patterns|=pattern}else{s.errors+=1}
}
struct TestSink{stats:Arc<Mutex<Observed>>,tx:Option<std::sync::mpsc::SyncSender<Vec<u8>>>,worker:Option<std::thread::JoinHandle<()>>,meta:SessionMeta}
impl TestSink{
 fn new(stats:Arc<Mutex<Observed>>,meta:SessionMeta)->Self{
  let (tx,rx)=std::sync::mpsc::sync_channel::<Vec<u8>>(16);let x=stats.clone();
  let worker=std::thread::spawn(move||{
   let mut decoder=Decoder::new().unwrap();
   while let Ok(au)=rx.recv(){
    match decoder.decode(&au){Ok(Some(y))=>inspect(&x,&y),Ok(None)=>{},Err(_)=>x.lock().unwrap().errors+=1}
   }
   match decoder.flush_remaining(){Ok(m)=>{for y in m{inspect(&x,&y)}},Err(_)=>x.lock().unwrap().errors+=1}
  });
  Self{stats,tx:Some(tx),worker:Some(worker),meta}
 }
}
impl MediaSink for TestSink{
 fn begin(&mut self,s:&SessionMeta)->SinkStatus{if s.epoch==self.meta.epoch{SinkStatus::Accepted}else{SinkStatus::Rejected}}
 fn audio(&mut self,m:&AudioMeta,d:&[u8])->SinkStatus{
  if d.len()!=m.frame_count as usize*4||m.epoch!=self.meta.epoch{return SinkStatus::Rejected}
  self.stats.lock().unwrap().audio+=u64::from(m.frame_count);SinkStatus::Accepted
 }
 fn video(&mut self,m:&VideoMeta,d:&[u8])->SinkStatus{
  if m.pts_us!=m.dts_us||m.epoch!=self.meta.epoch||d.len()<1000{return SinkStatus::Rejected}
  if self.tx.as_ref().unwrap().try_send(d.to_vec()).is_err(){return SinkStatus::Backpressure}
  let mut s=self.stats.lock().unwrap();s.aus+=1;s.max_video_pts=s.max_video_pts.max(m.pts_us);SinkStatus::Accepted
 }
 fn end(&mut self,_:&SessionMeta,_:u32)->SinkStatus{
  self.tx.take();if let Some(t)=self.worker.take(){if t.join().is_err(){return SinkStatus::Rejected}}
  SinkStatus::Accepted
 }
}
#[test]
fn scoped_owned_window_mf_h264_through_independent_quic_processes(){
 let host=PathBuf::from(env!("CARGO_BIN_EXE_tailremote-loopback-host"));
 assert!(host.with_file_name("tailremote-wgc-mf-helper.exe").is_file());
 let mut prior=None;
 for (i,mode) in ["live","revoke","close"].into_iter().enumerate(){
  std::env::set_var("TAILREMOTE_WGC_SELFTEST",mode);
  let p=OwnerPolicy{sample_rate:48000,hybrid:false,seconds:4,impair:false};
  let mut h=DemoHandle::launch(host.clone(),p,(i+1) as u64,prior).unwrap();
  let until=Instant::now()+Duration::from_secs(30);
  let prepared=loop{
   if let Some(x)=h.try_ready(){break x.unwrap()}assert!(Instant::now()<until);thread::sleep(Duration::from_millis(10));};
  assert_ne!(prepared.host_pid,std::process::id());assert_eq!(prepared.policy,p);
  let stats=Arc::new(Mutex::new(Observed::default()));let owned=stats.clone();
  h.authorize_ready(Box::new(move|meta|Box::new(TestSink::new(owned,meta)))).unwrap();
  thread::sleep(Duration::from_millis(400));h.request_keyframe();
  let until=Instant::now()+Duration::from_secs(30);let r=loop{
   if let Some(x)=h.result(){break x.unwrap()}assert!(Instant::now()<until);thread::sleep(Duration::from_millis(10));};
  h.stop();let x=stats.lock().unwrap();
  println!("{}",serde_json::json!({"scoped_capture":mode,"proof":r,"decoded":x.decoded,"audio":x.audio,"errors":x.errors,"pixel_mask":x.patterns,"last_video_pts":x.max_video_pts}));
  assert_eq!(x.errors,0);assert_eq!(x.aus,x.decoded);assert!(x.decoded>=8);assert_eq!(x.patterns,3);
  assert_eq!(x.audio,prepared.session.total_audio_frames);assert!(r.exact_digest_match);
  assert_eq!(r.host.capture_mode,(i+1) as u64);assert_eq!(r.host.capture_mask,3);assert!(r.host.capture_acquired>=2);
  assert!(r.host.capture_generation>0&&r.host.capture_stop_us>0&&r.host.capture_stop_verified==1&&r.host.capture_late_sent==0);
  assert!(r.host.max_fragments>=2&&r.host.video_fragments>r.host.video_aus&&r.child_exit_success);
  assert!(r.closed_handle_rejected);if i>0{
   assert!(r.stale_epoch_rejected);
   assert_eq!(r.dispatch.video_stop_signals,1);assert!(r.quality.video_stopped);
   assert!(x.max_video_pts<2_500_000);
   assert!(r.host.video_aus<prepared.session.total_video_frames);
  }else{assert_eq!(r.dispatch.video_stop_signals,0);assert!(!r.quality.video_stopped);}
  prior=Some((prepared.session.generation,prepared.session.epoch));
 }
 std::env::remove_var("TAILREMOTE_WGC_SELFTEST");
}
