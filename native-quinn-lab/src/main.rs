// SPDX-License-Identifier: AGPL-3.0-or-later
//! Native secure loopback proof. No install, device, mic, screen, external
//! service, or real user content. Compare scheduler and path admission only.
mod auth;
mod control;
mod proxy;
mod receiver;
mod scheduler;
mod wire;
use anyhow::{anyhow,bail,Result};
use serde::Serialize;
use std::sync::{Arc,Mutex};
use tokio::time::{Instant,Duration,sleep_until,timeout};
use proxy::Path;
use wire::{Kind,Profile,MAX_SECONDS};
use scheduler::{Scheduler,RateController,PathFeedback,Feedback};

#[derive(Clone,Copy,Debug,Serialize)]
struct Case{pub name:&'static str,pub profile:Profile,pub path:Path,pub reorder_tolerant:bool}
const fn path(min_ms:u64,max_ms:u64,loss_permille:u32,capacity_bps:u64)->Path{
 Path{min_ms,max_ms,keep_order:min_ms==max_ms,loss_permille,capacity_bps}
}
const CASES:[Case;8]=[
 Case{name:"clean-6m",profile:Profile::Pcm4416,path:path(0,0,0,6_000_000),reorder_tolerant:false},
 Case{name:"100ms-reorder-6m-default",profile:Profile::Pcm4416,path:path(25,75,0,6_000_000),reorder_tolerant:false},
 Case{name:"100ms-reorder-6m",profile:Profile::Pcm4416,path:path(25,75,0,6_000_000),reorder_tolerant:true},
 Case{name:"100ms-reorder-loss05-6m",profile:Profile::Pcm4416,path:path(25,75,5,6_000_000),reorder_tolerant:true},
 Case{name:"100ms-reorder-loss05-2m6",profile:Profile::Pcm4416,path:path(25,75,5,2_600_000),reorder_tolerant:true},
 Case{name:"100ms-reorder-loss3-2m6",profile:Profile::Pcm4416,path:path(25,75,30,2_600_000),reorder_tolerant:true},
 Case{name:"100ms-reorder-loss3-2m6-lowrate-fixture",profile:Profile::LowRateFixture,path:path(25,75,30,2_600_000),reorder_tolerant:true},
 Case{name:"100ms-reorder-loss05-6m-48-24",profile:Profile::Pcm4824,path:path(25,75,5,6_000_000),reorder_tolerant:true},
];
#[cfg(windows)]
struct LabTimer;
#[cfg(windows)]
#[link(name="winmm")]
extern "system"{
 fn timeBeginPeriod(ms:u32)->u32;
 fn timeEndPeriod(ms:u32)->u32;
}
#[cfg(windows)]
impl LabTimer{
 fn request()->Result<Self>{
  // Scoped CI-lab timer resolution only. Match every successful request
  // with timeEndPeriod; no persistent change to the user's computer.
  if unsafe{timeBeginPeriod(1)}!=0{bail!("Windows 1ms lab timer resolution unavailable")}
  Ok(Self)
 }
}
#[cfg(windows)]
impl Drop for LabTimer{fn drop(&mut self){unsafe{timeEndPeriod(1);}}}
#[derive(Serialize)]
struct Report{
 case:Case,seconds:u32,sender:scheduler::QueueStats,receiver:receiver::RxMetrics,
 control:control::ControlStats,proxy:[proxy::Stats;2],
 target_rate_samples:Vec<scheduler::RateSample>,target_final_bps:u64,target_min_bps:u64,target_max_bps:u64,
 overload_intervals:u64,video_frames_generated:u32,video_generated_body_bytes:u64,
 quinn_rtt_ms:f64,quinn_cwnd:u64,quinn_lost_packets:u64,quinn_sent_packets:u64,
 max_tick_late_us:u64,
}
async fn run_case(case:Case,seconds:u32)->Result<Report>{
 let m=auth::Material::new()?;
 let (se,ce)=auth::loop_endpoints(&m,case.reorder_tolerant)?;
 let proxy=proxy::Proxy::new(ce.local_addr()?,se.local_addr()?,case.path).await?;
 let addr=proxy.front();
 let (s,c)=tokio::join!(async{
  let incoming=se.accept().await.ok_or_else(||anyhow!("no server connection"))?;
  Ok::<_,anyhow::Error>(incoming.await?)
 },async{Ok::<_,anyhow::Error>(ce.connect(addr,auth::NAME)?.await?)});
 let server=s?;let client=c?;
 auth::verify(&server)?;auth::verify(&client)?;
 let streams=control::negotiate(&client,&server,case.profile,seconds).await?;
 let epoch=streams.epoch;proxy.activate_loss();
 let origin=Instant::now();
 let rx=Arc::new(Mutex::new(receiver::Receiver::new(case.profile,epoch,seconds)));
 let fb=Arc::new(Mutex::new(Feedback::default()));
 let receive_task=tokio::spawn(receiver::receive(client.clone(),rx.clone(),origin,origin+Duration::from_secs(u64::from(seconds))+Duration::from_millis(850)));
 let control_task=tokio::spawn(control::probes(streams,origin,seconds,case.profile,rx.clone(),fb.clone()));
 let mut controller=RateController::new(case.profile);let mut q=Scheduler::new(case.profile,controller.rate_bps);
 let mut audio_seq=0u32;let mut video_seq=0u32;let mut video_frame=0u32;let mut video_bytes=0u64;
 let mut next_rate_us=250_000u64;let mut min_rate=controller.rate_bps;let mut max_rate=controller.rate_bps;
 let mut next_tick=origin;let mut tick_late=0u64;let send_end_us=u64::from(seconds)*1_000_000;
 let audio_count=case.profile.audio_count(seconds);
 loop{
  sleep_until(next_tick).await;
  tick_late=tick_late.max(Instant::now().saturating_duration_since(next_tick).as_micros() as u64);
  let now=origin.elapsed().as_micros() as u64;
  if now>=next_rate_us&&now<=send_end_us{
   let st=server.stats().path;let received=*fb.lock().unwrap();
   let rate=controller.update(now,PathFeedback{cwnd:st.cwnd,rtt_us:st.rtt.as_micros() as u64,lost:st.lost_packets},received,&q.stats);
   q.set_video_rate(rate);min_rate=min_rate.min(rate);max_rate=max_rate.max(rate);
   // No rapid catch-up loop after a missed scheduler tick.
   next_rate_us=now+250_000;
  }
  while audio_seq<audio_count&&case.profile.stamp(audio_seq)<=now{
   let p=wire::make(Kind::Audio,case.profile,epoch,audio_seq,audio_seq,0,1,case.profile.stamp(audio_seq),case.profile.body());
   q.enqueue_audio(p);audio_seq+=1;
  }
  while video_frame<seconds*30&&u64::from(video_frame)*1_000_000/30<=now{
   let stamp=u64::from(video_frame)*1_000_000/30;
   // Synthetic encoder accepts current bitrate before producing an entire
   // frame; adapt generated bytes, not just throw random video packets away.
   let frame_size=(controller.rate_bps/(8*30)) as usize;
   let frags=frame_size.div_ceil(wire::MAX_BODY) as u16;
   let mut packets=Vec::with_capacity(frags as usize);
   let mut left=frame_size;
   for frag in 0..frags{
    let n=left.min(wire::MAX_BODY);left-=n;
    packets.push(wire::make(Kind::Video,case.profile,epoch,video_seq,video_frame,frag,frags,stamp,n));video_seq+=1;
   }
   video_bytes+=frame_size as u64;q.enqueue_video(packets);video_frame+=1;
  }
  for _ in 0..8{
   let Some(p)=q.poll(now,server.datagram_send_buffer_space())else{break};
   // Never send_datagram_wait. Only the single scheduler task submits
   // DATAGRAMs, so video won't accidentally evict admitted audio.
   debug_assert!(!p.replace_older||p.packet.kind==Kind::Audio);
   let ok=server.send_datagram(p.packet.bytes.clone()).is_ok();q.account(&p,now,ok);
  }
  if now>=send_end_us+100_000 && q.empty(){break}
  if now>send_end_us+250_000{bail!("bounded media drain unexpectedly stuck")}
  next_tick+=Duration::from_millis(1);
  if next_tick<Instant::now(){next_tick=Instant::now()+Duration::from_millis(1);}
 }
 receive_task.await?;
 let control=control_task.await??;
 let r=rx.lock().unwrap().finish();let st=server.stats().path;let routes=proxy.stats();
 server.close(0u32.into(),b"isolated test completed");client.close(0u32.into(),b"isolated test completed");
 Ok(Report{case,seconds,sender:q.stats,receiver:r,control,proxy:routes,
  target_rate_samples:controller.samples,target_final_bps:controller.rate_bps,target_min_bps:min_rate,target_max_bps:max_rate,
  overload_intervals:controller.overload_intervals,video_frames_generated:video_frame,video_generated_body_bytes:video_bytes,
  quinn_rtt_ms:st.rtt.as_secs_f64()*1000.0,quinn_cwnd:st.cwnd,quinn_lost_packets:st.lost_packets,quinn_sent_packets:st.sent_packets,
  max_tick_late_us:tick_late})
}
fn assert_report(r:&Report)->Result<()>{
 if r.receiver.invalid!=0||r.receiver.replay!=0||r.control.invalid!=0||r.control.received!=r.control.planned||r.control.sent!=r.control.planned||
  r.sender.generated[0]!=u64::from(r.case.profile.audio_count(r.seconds))||r.video_frames_generated!=r.seconds*30||
  r.sender.api_errors!=[0,0]||r.sender.peak_audio_packets>scheduler::AUDIO_CAP||r.sender.peak_video_frames>scheduler::VIDEO_FRAMES_CAP||
  r.proxy.iter().any(|s|s.oversize!=0||s.unexpected!=0||s.queue_overflow!=0||s.send_error!=0){bail!("wire/control/bounds invariant failed")}
 if r.case.name=="clean-6m"{
  // Fail on a broken baseline, but emit truthful metrics in all impaired
  // cases. These are capture-to-arrival, not device playback/quality tests.
  if r.receiver.ontime[0]*100<r.sender.generated[0]*99||r.receiver.complete_video_frames*100<u64::from(r.video_frames_generated)*90{
   bail!("clean baseline below 99% audio or 90% complete video")
  }
 }
 Ok(())
}
#[tokio::main(flavor="multi_thread",worker_threads=4)]
async fn main()->Result<()>{
 #[cfg(windows)] let _timer=LabTimer::request()?;
 let mut seconds=5u32;let mut quick=false;let mut selected=None;
 let mut args=std::env::args().skip(1);
 while let Some(a)=args.next(){match a.as_str(){
  "--seconds"=>seconds=args.next().ok_or_else(||anyhow!("missing seconds"))?.parse()?,
  "--quick"=>quick=true,"--case"=>selected=Some(args.next().ok_or_else(||anyhow!("missing case"))?),
  _=>bail!("unknown option; use --seconds, --quick, or --case")
 }}
 if seconds<1||seconds>MAX_SECONDS{bail!("bounded duration 1..8 seconds")}
 let mut count=0;
 for (i,c) in CASES.into_iter().enumerate(){
  if let Some(ref s)=selected{if s!=c.name{continue}}else if quick&&i!=0&&i!=2&&i!=4{continue}
  count+=1;
  let r=timeout(Duration::from_secs(u64::from(seconds)+18),run_case(c,seconds)).await??;
  println!("{}",serde_json::to_string(&r)?);
  assert_report(&r)?;
 }
 if count==0{bail!("no matching case")}
 Ok(())
}
