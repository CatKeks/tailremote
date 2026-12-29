// SPDX-License-Identifier: AGPL-3.0-or-later
//! Native hybrid PCM protection lab. Actual QUIC mTLS UDP + libopus, only
//! synthetic non-musical signal. No device I/O, public listener or user media.
#[path="../../native-quinn-lab/src/auth.rs"] mod auth;
mod signal;mod wire;mod scheduler;mod proxy;mod receiver;mod control;
use anyhow::{anyhow,bail,Result};use bytes::Bytes;use serde::Serialize;use std::sync::{Arc,Mutex};
use tokio::time::{Instant,Duration,sleep_until,timeout};
use tailremote_hybrid_pcm_lab::adapter::{self,SessionMeta,AudioMeta,Dispatcher,MediaSink,Quality,PushResult};
#[cfg(feature="h264-fixture")]mod adapter_fixture;
use signal::{Rate,Mode,Signal,ShadowEncoder,FEC_GROUP,PCM_FRAMES};
use wire::{Kind,Session,MAX_SECONDS};
use scheduler::{Queue,Controller,PathFeedback,Feedback,AdmissionFeedback,GuardPhase};
use proxy::{Path,Blackout,Transient};
#[cfg(windows)]struct LabTimer;
#[cfg(windows)]#[link(name="winmm")]extern "system"{fn timeBeginPeriod(ms:u32)->u32;fn timeEndPeriod(ms:u32)->u32;}
#[cfg(windows)]impl LabTimer{fn request()->Result<Self>{if unsafe{timeBeginPeriod(1)}!=0{bail!("Windows 1ms lab timer resolution unavailable")}Ok(Self)}}
#[cfg(windows)]impl Drop for LabTimer{fn drop(&mut self){unsafe{timeEndPeriod(1);}}}
#[derive(Clone,Copy,Debug,Serialize)]
struct Case{pub name:&'static str,pub rate:Rate,pub mode:Mode,pub path:Path,pub drift_ppm:i32,pub long_seconds:u32}
const NONE:Blackout=Blackout{start_ms:0,duration_ms:0};
const BURSTS:[Blackout;2]=[Blackout{start_ms:1300,duration_ms:35},Blackout{start_ms:2800,duration_ms:45}];
const GAP:[Blackout;2]=[Blackout{start_ms:1500,duration_ms:656},NONE];
const fn p(min:u64,max:u64,loss:u32,cap:u64,blackouts:[Blackout;2])->Path{Path{min_ms:min,max_ms:max,keep_order:min==max,loss_permille:loss,capacity_bps:cap,blackouts,transient:None}}
const fn c(name:&'static str,rate:Rate,mode:Mode,path:Path)->Case{Case{name,rate,mode,path,drift_ppm:0,long_seconds:0}}
const R:Rate=Rate::R48000;const L:Rate=Rate::R44100;
const P6:Path=p(25,75,5,6_000_000,[NONE;2]);const P26:Path=p(25,75,5,2_600_000,[NONE;2]);
const P3:Path=p(25,75,30,2_600_000,[NONE;2]);const P63:Path=p(25,75,30,6_000_000,[NONE;2]);
const CASES:[Case;30]=[
 c("clean-hybrid192",R,Mode::Hybrid192,p(0,0,0,6_000_000,[NONE;2])),
 c("6m-reorder-raw0",R,Mode::Raw,p(25,75,0,6_000_000,[NONE;2])),
 c("6m-loss05-raw",R,Mode::Raw,P6),c("6m-loss05-fec",R,Mode::Fec,P6),
 c("6m-loss05-shadow192",R,Mode::Shadow192,P6),c("6m-loss05-hybrid192",R,Mode::Hybrid192,P6),
 c("2m6-loss05-raw",R,Mode::Raw,P26),c("2m6-loss05-fec",R,Mode::Fec,P26),
 c("2m6-loss05-shadow128",R,Mode::Shadow128,P26),c("2m6-loss05-hybrid128",R,Mode::Hybrid128,P26),
 c("2m6-loss3-raw",R,Mode::Raw,P3),c("2m6-loss3-shadow128",R,Mode::Shadow128,P3),c("2m6-loss3-hybrid128",R,Mode::Hybrid128,P3),
 c("6m-loss3-shadow256",R,Mode::Shadow256,P63),c("6m-loss3-hybrid256",R,Mode::Hybrid256,P63),
 c("6m-bursts-raw",R,Mode::Raw,p(25,75,0,6_000_000,BURSTS)),
 c("6m-bursts-hybrid192",R,Mode::Hybrid192,p(25,75,0,6_000_000,BURSTS)),
 c("6m-gap656-raw",R,Mode::Raw,p(25,75,0,6_000_000,GAP)),
 c("6m-gap656-hybrid192",R,Mode::Hybrid192,p(25,75,0,6_000_000,GAP)),
 c("44-2m6-loss05-hybrid128",L,Mode::Hybrid128,P26),
 Case{name:"44-6m-long-drift-hybrid128",rate:L,mode:Mode::Hybrid128,path:P6,drift_ppm:100,long_seconds:20},
 c("guard-clean192",R,Mode::Guard192,p(0,0,0,6_000_000,[NONE;2])),
 c("guard-6m-loss05-192",R,Mode::Guard192,P6),
 c("guard-2m6-loss05-128",R,Mode::Guard128,P26),
 c("guard-2m6-loss3-128",R,Mode::Guard128,P3),
 c("guard-6m-loss3-192",R,Mode::Guard192,P63),
 c("guard-6m-gap656-192",R,Mode::Guard192,p(25,75,0,6_000_000,GAP)),
 c("guard-44-2m6-loss05-128",L,Mode::Guard128,P26),
 Case{name:"guard-transient-12s-192",rate:R,mode:Mode::Guard192,path:Path{min_ms:25,max_ms:75,keep_order:false,loss_permille:0,
 capacity_bps:6_000_000,blackouts:[NONE;2],transient:Some(Transient{start_ms:2000,duration_ms:2000,capacity_bps:2_600_000,loss_permille:30})},drift_ppm:0,long_seconds:12},
 Case{name:"guard-gap656-recover12-192",rate:R,mode:Mode::Guard192,path:p(25,75,0,6_000_000,GAP),drift_ppm:0,long_seconds:12},

];
struct AdapterPlan{
 generation:u64,video:Arc<Vec<Bytes>>,previous:Option<(u64,u64)>,
 factory:Box<dyn FnOnce(SessionMeta,Arc<Signal>,Arc<Vec<Bytes>>)->Box<dyn MediaSink>+Send>,
}
#[derive(Serialize)]
struct AdapterReport{generation:u64,epoch:u64,dispatch:adapter::DispatchStats,receiver:receiver::AdapterRxStats,stale_rejected:bool,closed_rejected:bool}
#[derive(Serialize)]
struct Report{
 case:Case,seconds:u32,libopus:String,lookahead_48k_samples:u32,lookahead_ms:f64,max_encode_us:u128,max_opus_packet_bytes:usize,
 source_clock_delta_ms:f64,pcm_blocks:u32,playout_budget_ms:f64,sender:scheduler::TxStats,receiver:receiver::RxStats,
 control:control::ControlStats,proxy:[proxy::Stats;2],rate_samples:Vec<scheduler::RateSample>,overload_intervals:u64,
 final_video_bps:u64,guard_switches:u64,fallback_intervals:u64,probe_intervals:u64,probe_failures:u64,full_recoveries:u64,primary_level_final:u8,admitted_per_sec:Vec<u64>,video_frames_generated:u32,body_generated_bps:[u64;4],body_submitted_bps:[u64;4],
 quinn_cwnd:u64,quinn_lost_packets:u64,quinn_rtt_ms:f64,max_tick_late_us:u64,
 adapter:Option<AdapterReport>,
 exact_fraction:f64,opus_repair_fraction:f64,conceal_fraction:f64,
}
async fn run_case(case:Case,seconds:u32,plan:Option<AdapterPlan>)->Result<Report>{
 let mut s=Session{rate:case.rate,mode:case.mode,seconds,drift_ppm:case.drift_ppm,epoch:0};s.static_validate()?;
 let stimulus=Arc::new(Signal::new(s.rate,seconds));
 let mut enc=if s.mode.bitrate()>0{Some(ShadowEncoder::new(s.mode.bitrate())?)}else{None};
 let lookahead=enc.as_ref().map_or(0,|e|e.lookahead);
 let material=auth::Material::new()?;let (se,ce)=auth::loop_endpoints(&material,true)?;
 let path=proxy::Proxy::new(ce.local_addr()?,se.local_addr()?,case.path).await?;
 let addr=path.front();
 let (server,client)=tokio::join!(async{
  let i=se.accept().await.ok_or_else(||anyhow!("no incoming connection"))?;Ok::<_,anyhow::Error>(i.await?)
 },async{Ok::<_,anyhow::Error>(ce.connect(addr,auth::NAME)?.await?)});
 let server=server?;let client=client?;auth::verify(&server)?;auth::verify(&client)?;
 if server.max_datagram_size().unwrap_or(0)<wire::HEADER+wire::MAX_BODY{bail!("hybrid datagram MTU unavailable")}
 let streams=control::negotiate(&client,&server,s,lookahead).await?;s.epoch=streams.epoch;
 let ledger:receiver::Ledger=Arc::new(Mutex::new(vec![None;s.count(Kind::Opus) as usize]));
 let rx=Arc::new(Mutex::new(receiver::Receiver::new(s,stimulus.clone(),ledger.clone(),lookahead)?));
 let mut dispatcher=None;let mut real_video:Option<Arc<Vec<Bytes>>>=None;let mut stale_rejected=false;
 if let Some(plan)=plan{
  if plan.video.len()!=seconds as usize*30||plan.video.iter().any(|a|a.is_empty()||a.len()>13*wire::MAX_BODY){bail!("fixture video shape")}
  let room=if s.mode.bitrate()>0{adapter::ROOM_HYBRID}else{adapter::ROOM_PCM};
  let meta=SessionMeta::new(plan.generation,s.epoch,s.rate.hz(),64,64,30,u64::from(s.count(Kind::Pcm))*PCM_FRAMES as u64,u64::from(seconds)*30).with_room(room,s.mode.guarded());
  let a=stimulus.clone();let v=plan.video.clone();let f=plan.factory;
  let d=Dispatcher::new(meta,move||f(meta,a,v)).map_err(|e|anyhow!(e))?;let h=d.handle();
  if let Some((generation,epoch))=plan.previous{
   if epoch==s.epoch{bail!("reconnect must negotiate new epoch")}
   let mut old=AudioMeta::new(meta,0,0,PCM_FRAMES as u32,0,Quality::Direct);old.generation=generation;old.epoch=epoch;
   stale_rejected=h.push_audio(old,vec![0;PCM_FRAMES*4])==PushResult::Stale;
   if !stale_rejected{bail!("stale generation was accepted")}
  }
  rx.lock().unwrap().attach_adapter(h,plan.video.clone());real_video=Some(plan.video);dispatcher=Some(d);
 }
 let mode_status:control::ModeStatus=Arc::new(Mutex::new([adapter::ACTUAL_PCM,adapter::REASON_POLICY,4]));
 let feedback=Arc::new(Mutex::new(Feedback::default()));
 let origin=Instant::now();path.activate_loss(origin);
 let recv=tokio::spawn(receiver::receive(client.clone(),rx.clone(),origin,origin+Duration::from_secs(u64::from(seconds))+Duration::from_millis(850)));
 let play=tokio::spawn(receiver::play(rx.clone(),s,origin));let ctrl=tokio::spawn(control::probes(streams,origin,s,rx.clone(),feedback.clone(),mode_status.clone(),dispatcher.as_ref().map(|d|d.handle())));
 let mut ctl=Controller::new(s.rate,s.mode);let mut queue=Queue::new(ctl.video_bps,s.mode.guarded());
 let mut pcm_seq=0u32;let mut parity_seq=0u32;let mut opus_seq=0u32;let mut video_seq=0u32;let mut frame_seq=0u32;
 let mut max_encode_us=0u128;let mut max_packet=0usize;let mut max_tick_late=0u64;let mut next_rate=250000u64;let mut next_tick=origin;
 let send_end=u64::from(seconds)*1_000_000;
 let mut admitted_prefix=Vec::with_capacity(s.count(Kind::Pcm) as usize+1);admitted_prefix.push(0u64);
 let mut admitted_per_sec=vec![0u64;seconds as usize];
 loop{
  sleep_until(next_tick).await;
  max_tick_late=max_tick_late.max(Instant::now().saturating_duration_since(next_tick).as_micros() as u64);
  let now=origin.elapsed().as_micros() as u64;
  if now>=next_rate&&now<=send_end{
   let st=server.stats().path;let received=*feedback.lock().unwrap();
   let through=received.played().min((admitted_prefix.len()-1) as u64) as usize;
   let a=AdmissionFeedback{next_seq:pcm_seq,total_admitted:*admitted_prefix.last().unwrap(),admitted_through_played:admitted_prefix[through]};
   ctl.update(now,PathFeedback{cwnd:st.cwnd,rtt_us:st.rtt.as_micros() as u64,lost:st.lost_packets},received,&queue.stats,a);
   if s.mode.guarded(){
    let mut status=mode_status.lock().unwrap();
    let next=match ctl.phase{
     GuardPhase::Full=>[adapter::ACTUAL_PCM,if ctl.full_recoveries>0{adapter::REASON_RECOVERED}else{adapter::REASON_POLICY},4],
     GuardPhase::Fallback=>[adapter::ACTUAL_OPUS,adapter::REASON_CONGESTION,0],
     GuardPhase::Probe=>[adapter::ACTUAL_PROBE,adapter::REASON_PROBE,u32::from(ctl.primary_level)],
    };
    if *status!=next{*status=next;}
   }
   queue.set_video(ctl.video_bps);queue.set_primary(ctl.primary_enabled);next_rate=now+250000;
  }
  while pcm_seq<s.count(Kind::Pcm)&&s.stamp(Kind::Pcm,pcm_seq,pcm_seq)<=now{
   let body=stimulus.pcm(pcm_seq);let allow=ctl.should_admit(pcm_seq);
   let count=*admitted_prefix.last().unwrap()+if allow{1}else{0};admitted_prefix.push(count);
   let sec=((s.rate.pcm_end_us(pcm_seq)/1_000_000) as usize).min(seconds as usize-1);
   if allow{admitted_per_sec[sec]+=1;}
   queue.enqueue_audio(wire::make(s,Kind::Pcm,pcm_seq,pcm_seq,0,1,&body),allow);pcm_seq+=1;
  }
  if s.mode.fec(){while parity_seq<s.count(Kind::Parity)&&s.stamp(Kind::Parity,parity_seq,parity_seq)<=now{
   // Equal-size single-erasure parity, computed only when all four source
   // blocks have been captured; never an indiscriminate duplicate.
   let body=stimulus.parity(parity_seq);queue.enqueue_audio(wire::make(s,Kind::Parity,parity_seq,parity_seq,0,1,&body),ctl.parity_enabled);
   parity_seq+=1;
  }}
  if let Some(e)=enc.as_mut(){
   while opus_seq<s.count(Kind::Opus)&&s.stamp(Kind::Opus,opus_seq,opus_seq)<=now{
    let t=std::time::Instant::now();let body=e.encode(&stimulus,opus_seq)?;max_encode_us=max_encode_us.max(t.elapsed().as_micros());max_packet=max_packet.max(body.len());
    ledger.lock().unwrap()[opus_seq as usize]=Some(Bytes::copy_from_slice(&body));
    queue.enqueue_audio(wire::make(s,Kind::Opus,opus_seq,opus_seq,0,1,&body),true);opus_seq+=1;
   }
  }
  while frame_seq<seconds*30&&s.stamp(Kind::Video,video_seq,frame_seq)<=now{
   let fixture=real_video.as_ref().map(|v|&v[frame_seq as usize]);
   let size=fixture.map_or((ctl.video_bps/(8*30)) as usize,|b|b.len());let frags=size.div_ceil(wire::MAX_BODY) as u16;
   let mut left=size;let mut offset=0;let mut group=Vec::with_capacity(frags as usize);
   for frag in 0..frags{
    let n=left.min(wire::MAX_BODY);left-=n;let body=fixture.map_or_else(||wire::video_bytes(video_seq,n),|b|b[offset..offset+n].to_vec());offset+=n;
    group.push(wire::make(s,Kind::Video,video_seq,frame_seq,frag,frags,&body));video_seq+=1;
   }
   queue.enqueue_video(group);frame_seq+=1;
  }
  for _ in 0..12{
   let Some(p)=queue.poll(now,server.datagram_send_buffer_space())else{break};
   // Nonblocking, primary/secondary priority and bounded carrier space.
   let ok=server.send_datagram(p.data.clone()).is_ok();queue.account(&p,now,ok);
  }
  if now>=send_end+140000&&queue.empty(){break}
  if now>send_end+300000{bail!("bounded media drain stuck")}
  next_tick+=Duration::from_millis(1);
  if next_tick<Instant::now(){next_tick=Instant::now()+Duration::from_millis(1);}
 }
 play.await??;recv.await?;let control=ctrl.await?;
 let r=rx.lock().unwrap().finish(case.path.blackouts)?;let st=server.stats().path;let proxy=path.stats();
 server.close(0u32.into(),b"hybrid lab end");client.close(0u32.into(),b"hybrid lab end");
 let adapter=if let Some(mut d)=dispatcher{
  let h=d.handle();let meta=h.meta();let _=d.stop(0);
  let old=AudioMeta::new(meta,0,0,PCM_FRAMES as u32,0,Quality::Direct);
  let closed_rejected=h.push_audio(old,vec![0;PCM_FRAMES*4])==PushResult::Closed;
  let rxstats=rx.lock().unwrap().adapter_stats().ok_or_else(||anyhow!("adapter stats missing"))?;
  Some(AdapterReport{generation:meta.generation,epoch:meta.epoch,dispatch:h.stats(),receiver:rxstats,stale_rejected,closed_rejected})
 }else{None};
 let count=s.count(Kind::Pcm);let denominator=f64::from(count);
 let exact_fraction=(r.direct_blocks+r.fec_exact_blocks) as f64/denominator;
 let opus_repair_fraction=r.opus_repair_blocks as f64/denominator;
 let conceal_fraction=(r.opus_plc_blocks+r.fade_blocks+r.muted_blocks) as f64/denominator;
 let body_generated_bps=queue.stats.body_bytes_generated.map(|v|v*8/u64::from(seconds));
 let body_submitted_bps=queue.stats.body_bytes_submitted.map(|v|v*8/u64::from(seconds));
 Ok(Report{case,seconds,libopus:opus::version().into(),lookahead_48k_samples:lookahead,lookahead_ms:f64::from(lookahead)/48.0,
  max_encode_us,max_opus_packet_bytes:max_packet,source_clock_delta_ms:(signal::capture_wall_us(s.rate.pcm_end_us(count-1),s.drift_ppm) as f64-s.rate.pcm_end_us(count-1) as f64)/1000.0,
  pcm_blocks:count,playout_budget_ms:wire::PLAYOUT_US as f64/1000.0,sender:queue.stats,receiver:r,control,proxy,
  rate_samples:ctl.samples,overload_intervals:ctl.overloads,final_video_bps:ctl.video_bps,guard_switches:ctl.guard_switches,fallback_intervals:ctl.fallback_intervals,probe_intervals:ctl.probe_intervals,probe_failures:ctl.probe_failures,full_recoveries:ctl.full_recoveries,primary_level_final:ctl.primary_level,admitted_per_sec,video_frames_generated:frame_seq,
  body_generated_bps,body_submitted_bps,quinn_cwnd:st.cwnd,quinn_lost_packets:st.lost_packets,quinn_rtt_ms:st.rtt.as_secs_f64()*1000.0,
  max_tick_late_us:max_tick_late,adapter,exact_fraction,opus_repair_fraction,conceal_fraction})
}
fn assert_report(r:&Report)->Result<()>{
 let a=&r.receiver;let expected=u64::from(r.pcm_blocks);
 if a.invalid!=0||a.replay!=0||a.peak_buffers[0]>164||a.peak_buffers[1]>42||a.peak_buffers[2]>65||r.control.invalid!=0||r.sender.errors!=[0;4]||
  r.sender.generated[0]!=expected||r.video_frames_generated!=r.seconds*30||
  a.direct_blocks+a.fec_exact_blocks+a.opus_repair_blocks+a.opus_plc_blocks+a.fade_blocks+a.muted_blocks!=expected||
  a.exact_valid_sample_values!=(a.direct_blocks+a.fec_exact_blocks)*(PCM_FRAMES*2) as u64||
  a.sample_values!=expected*(PCM_FRAMES*2) as u64||
  r.proxy.iter().any(|p|p.queue_overflow!=0||p.oversize!=0||p.unexpected!=0||p.send_error!=0){bail!("wire/playout/control/bounds invariant")}
 if r.case.mode.fec()&&r.sender.generated[1]!=expected/u64::from(FEC_GROUP){bail!("parity count")}
 if r.case.mode.bitrate()>0&&(r.sender.generated[2]!=u64::from(r.seconds)*100+1||r.lookahead_48k_samples==0){bail!("real Opus shadow count")}
 if matches!(r.case.name,"clean-hybrid192"|"guard-clean192")&&(r.exact_fraction<0.99||r.receiver.video_complete*100<u64::from(r.video_frames_generated)*90||r.control.received!=r.control.planned){
  bail!("clean baseline below exact/video/control quality gate")
 }
 Ok(())
}
#[tokio::main(flavor="multi_thread",worker_threads=4)]
async fn main()->Result<()>{
 #[cfg(windows)]let _timer=LabTimer::request()?;
 let mut seconds=5u32;let mut quick=false;let mut selected=None;let mut codec_only=false;let mut guarded_only=false;let mut adapter_smoke=false;
 let mut args=std::env::args().skip(1);while let Some(a)=args.next(){match a.as_str(){
  "--seconds"=>seconds=args.next().ok_or_else(||anyhow!("missing seconds"))?.parse()?,
  "--quick"=>quick=true,"--case"=>selected=Some(args.next().ok_or_else(||anyhow!("missing case"))?),
  "--adapter-smoke"=>adapter_smoke=true,"--codec-only"=>codec_only=true,"--guarded-only"=>guarded_only=true,_=>bail!("unknown option"),
 }}
 if adapter_smoke{
  #[cfg(feature="h264-fixture")]return adapter_fixture::smoke().await;
  #[cfg(not(feature="h264-fixture"))]bail!("enable h264-fixture");
 }
 if seconds<1||seconds>MAX_SECONDS{bail!("bounded duration")}
 if selected.is_none()&&!guarded_only{
  for rate in [R,L]{for b in [128000,192000,256000]{
   println!("{}",serde_json::json!({"codec_probe":signal::codec_probe(rate,b)?}));
  }}
 }
 if codec_only{return Ok(())}
 let mut runs=0;
 for case in CASES{
  if let Some(ref n)=selected{if n!=case.name{continue}}else if guarded_only{
   if !case.mode.guarded(){continue}if quick&&!matches!(case.name,"guard-clean192"|"guard-2m6-loss05-128"|"guard-2m6-loss3-128"|"guard-44-2m6-loss05-128"){continue}
  }else if case.mode.guarded()||quick&&!matches!(case.name,"clean-hybrid192"|"6m-loss05-hybrid192"|"2m6-loss05-hybrid128"|"44-2m6-loss05-hybrid128"){continue}
  runs+=1;let dur=if case.long_seconds>0{case.long_seconds}else{seconds};
  let r=timeout(Duration::from_secs(u64::from(dur)+20),run_case(case,dur,None)).await??;
  println!("{}",serde_json::json!({"hybrid_case":r}));assert_report(&r)?;
 }
 if runs==0{bail!("no matching case")}Ok(())
}
