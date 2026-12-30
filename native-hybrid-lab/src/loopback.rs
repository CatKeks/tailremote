// SPDX-License-Identifier: AGPL-3.0-or-later
//! Independent, strictly loopback-only process proof. The child generates
//! synthetic source bytes; the viewer has NO source oracle. The parent
//! exchanges ephemeral mTLS server credentials over inherited stdin only.
//! Not a remote host, invitation service, or physical capture source.
use crate::{adapter::{self,AudioMeta,VideoMeta,SessionMeta,StatusMeta,Dispatcher,MediaSink,SinkStatus,Quality,PushResult},auth,signal::{Rate,Mode,Signal,ShadowEncoder,PCM_FRAMES},wire::{self,Kind,Session},scheduler::{Queue,Controller,GuardPhase,Feedback,PathFeedback,AdmissionFeedback},receiver,proxy::Blackout};
use anyhow::{anyhow,bail,Result};
use bytes::Bytes;
use rand::{RngCore,rngs::OsRng};
use ring::digest::{Context,SHA256};
use serde::Serialize;
use std::{io::{Read,Write,BufRead,BufReader},path::PathBuf,process::{Child,Command,Stdio},sync::{Arc,Mutex,atomic::{AtomicBool,AtomicU64,Ordering},mpsc},thread::{self,JoinHandle},time::Duration};
use tokio::{sync::{mpsc as async_mpsc,oneshot},time::{Instant,timeout,sleep_until,sleep}};
const WIDTH:u32=320;const HEIGHT:u32=240;const FPS:u32=30;
const PROFILE:usize=48;
const CONTROL_TIMEOUT:Duration=Duration::from_secs(8);
const NONE:Blackout=Blackout{start_ms:0,duration_ms:0};
#[cfg(windows)]struct Timer;
#[cfg(windows)]#[link(name="winmm")]extern "system"{fn timeBeginPeriod(ms:u32)->u32;fn timeEndPeriod(ms:u32)->u32;}
#[cfg(windows)]impl Timer{fn new()->Result<Self>{if unsafe{timeBeginPeriod(1)}!=0{bail!("1ms timer unavailable")}Ok(Self)}}
#[cfg(windows)]impl Drop for Timer{fn drop(&mut self){unsafe{timeEndPeriod(1);}}}
#[derive(Clone,Copy,Debug,Serialize,PartialEq,Eq)]
pub struct OwnerPolicy{pub sample_rate:u32,pub hybrid:bool,pub seconds:u32,pub impair:bool}
impl OwnerPolicy{
 pub fn validate(self)->Result<Self>{if ![44100,48000].contains(&self.sample_rate)||!(2..=12).contains(&self.seconds)||self.impair&&(!self.hybrid||self.seconds<4){bail!("unsupported localhost owner policy")}Ok(self)}
 fn rate(self)->Rate{if self.sample_rate==44100{Rate::R44100}else{Rate::R48000}}
 fn mode(self)->Mode{if self.hybrid{Mode::Guard192}else{Mode::Raw}}
 fn session(self,epoch:u64)->Session{Session{rate:self.rate(),mode:self.mode(),seconds:self.seconds,drift_ppm:0,epoch}}
 fn meta(self,generation:u64,epoch:u64)->SessionMeta{
  let s=self.session(epoch);SessionMeta::new(generation,epoch,self.sample_rate,WIDTH,HEIGHT,FPS,u64::from(s.count(Kind::Pcm))*PCM_FRAMES as u64,u64::from(self.seconds*FPS))
   .with_room(if self.hybrid{adapter::ROOM_HYBRID}else{adapter::ROOM_PCM},self.hybrid)
 }
 fn request(self)->[u8;12]{let mut b=[0;12];b[..4].copy_from_slice(&self.sample_rate.to_le_bytes());b[4..8].copy_from_slice(&self.seconds.to_le_bytes());b[8]=u8::from(self.hybrid);b[9]=u8::from(self.impair);b[10]=16;b[11]=1;b}
 fn parse_request(b:[u8;12])->Result<Self>{
  if b[8]>1||b[9]>1||b[10]!=16||b[11]!=1{bail!("policy bits, consent or version")}
  Self{sample_rate:u32::from_le_bytes(b[..4].try_into()?),seconds:u32::from_le_bytes(b[4..8].try_into()?),hybrid:b[8]==1,impair:b[9]==1}.validate()
 }
 fn offer(self,epoch:u64,lookahead:u32)->[u8;PROFILE]{
  let mut b=[0;PROFILE];b[..4].copy_from_slice(b"QLP1");b[4..16].copy_from_slice(&self.request());
  b[16..24].copy_from_slice(&epoch.to_le_bytes());b[24..28].copy_from_slice(&lookahead.to_le_bytes());
  b[28..32].copy_from_slice(&WIDTH.to_le_bytes());b[32..36].copy_from_slice(&HEIGHT.to_le_bytes());b[36..40].copy_from_slice(&FPS.to_le_bytes());
  b[40]=2;b[41]=adapter::H264_ANNEXB as u8;b[42]=adapter::ACTUAL_PCM as u8;b[43]=adapter::REASON_POLICY as u8;
  b[44]=u8::from(self.hybrid);b[45]=1; // owner consent to music; talkback byte46 remains 0
  b
 }
 fn parse_offer(self,b:[u8;PROFILE])->Result<(u64,u32)>{
  let epoch=u64::from_le_bytes(b[16..24].try_into()?);let lookahead=u32::from_le_bytes(b[24..28].try_into()?);
  if epoch==0||b!=self.offer(epoch,lookahead)||(!self.hybrid&&lookahead!=0)||(self.hybrid&&!(1..=960).contains(&lookahead)){bail!("incompatible or unapproved host offer")}
  Ok((epoch,lookahead))
 }
}
fn hex(d:&[u8])->String{d.iter().map(|x|format!("{x:02x}")).collect()}
fn send_pipe(mut w:impl Write,policy:OwnerPolicy,bundle:[Vec<u8>;3])->Result<()>{
 w.write_all(b"QLI1")?;w.write_all(&policy.request())?;
 for b in bundle{if b.len()>16384{bail!("bundle bound")}w.write_all(&(b.len() as u32).to_le_bytes())?;w.write_all(&b)?;}w.flush()?;Ok(())
}
fn recv_pipe(mut r:impl Read)->Result<(OwnerPolicy,[Vec<u8>;3])>{
 let mut tag=[0;4];r.read_exact(&mut tag)?;if &tag!=b"QLI1"{bail!("private pipe magic")}
 let mut p=[0;12];r.read_exact(&mut p)?;let policy=OwnerPolicy::parse_request(p)?;
 let mut bundle:[Vec<u8>;3]=std::array::from_fn(|_|Vec::new());
 for b in &mut bundle{let mut n=[0;4];r.read_exact(&mut n)?;let n=u32::from_le_bytes(n) as usize;if n==0||n>16384{bail!("identity length")}b.resize(n,0);r.read_exact(b)?;}
 Ok((policy,bundle))
}
struct ChildGuard(Child);
impl Drop for ChildGuard{fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}}
fn launch_child(path:PathBuf,policy:OwnerPolicy,m:&auth::Material,cancel:&AtomicBool)->Result<(ChildGuard,std::net::SocketAddr)>{
 let mut c=ChildGuard(Command::new(path).arg("--internal-pipe").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn()?);
 send_pipe(c.0.stdin.take().ok_or_else(||anyhow!("host stdin unavailable"))?,policy,m.server_bundle())?;
 let stdout=c.0.stdout.take().ok_or_else(||anyhow!("host stdout unavailable"))?;
 let (tx,rx)=mpsc::sync_channel(1);
 let reader=thread::spawn(move||{
  // Exactly one bounded readiness line, never credentials.
  let mut line=String::new();let out=BufReader::new(stdout).take(128).read_line(&mut line).map(|_|line);
  let _=tx.send(out);
 });
 let t=std::time::Instant::now();
 let line=loop{
  match rx.recv_timeout(Duration::from_millis(50)){Ok(x)=>break x?,Err(mpsc::RecvTimeoutError::Disconnected)=>bail!("host pipe closed"),Err(_)=>{}}
  if cancel.load(Ordering::Acquire)||t.elapsed()>Duration::from_secs(10){let _=c.0.kill();let _=reader.join();bail!("host preflight readiness timeout/cancel")}
 };
 let _=reader.join();
 let mut fields=line.split_whitespace();
 if fields.next()!=Some("READY"){bail!("host failed readiness")}
 let port:u16=fields.next().ok_or_else(||anyhow!("missing host port"))?.parse()?;
 let pid:u32=fields.next().ok_or_else(||anyhow!("missing host pid"))?.parse()?;
 if port==0||pid!=c.0.id()||fields.next().is_some(){bail!("invalid loopback child readiness")}
 Ok((c,std::net::SocketAddr::from(([127,0,0,1],port))))
}
// Actual H.264 frames encoded only in host child. Each is independently
// decodable IDR with SPS/PPS. Standard Annex-B filler NAL on small AUs forces
// multi-fragment stress without changing the displayed synthetic pixels.
fn nals(b:&[u8])->Vec<(u8,usize,usize)>{
 let mut starts=Vec::new();let mut i=0;
 while i+3<b.len(){let n=if b[i..].starts_with(&[0,0,0,1]){4}else if b[i..].starts_with(&[0,0,1]){3}else{0};
  if n>0&&i+n<b.len(){starts.push((b[i+n]&31,i));i+=n;}else{i+=1;}}
 starts.iter().enumerate().map(|(i,(t,a))|(*t,*a,starts.get(i+1).map_or(b.len(),|x|x.1))).collect()
}
fn video_fixture(count:u32)->Result<Vec<Bytes>>{
 use openh264::{OpenH264API,encoder::{Encoder,EncoderConfig,BitRate,FrameRate,IntraFramePeriod,Profile},formats::{RgbSliceU8,YUVBuffer}};
 let cfg=EncoderConfig::new().bitrate(BitRate::from_bps(700_000)).max_frame_rate(FrameRate::from_hz(FPS as f32)).skip_frames(false)
  .intra_frame_period(IntraFramePeriod::from_num_frames(1)).profile(Profile::Baseline).num_threads(1);
 let mut enc=Encoder::with_api_config(OpenH264API::from_source(),cfg).map_err(|e|anyhow!("{e:?}"))?;
 let (w,h)=(WIDTH as usize,HEIGHT as usize);let mut out=Vec::new();let mut sps=Vec::new();let mut pps=Vec::new();
 for f in 0..count{
  let mut rgb=vec![0u8;w*h*3];
  for y in 0..h{for x in 0..w{let p=(y*w+x)*3;let band=(x/40+f as usize/5)%8;let marker=(x+w-f as usize*4%w)%w<12;
   rgb[p]=if marker{245}else{(band*29) as u8};rgb[p+1]=if marker{20}else{((y+band*5)%256) as u8};rgb[p+2]=(255-band*28) as u8;}}
  if f>0{enc.force_intra_frame();}
  let yuv=YUVBuffer::from_rgb_source(RgbSliceU8::new(&rgb,(w,h)));
  let au=enc.encode(&yuv).map_err(|e|anyhow!("{e:?}"))?.to_vec();let ns=nals(&au);
  for (t,a,b) in ns.iter().copied(){if t==7{sps=au[a..b].to_vec();}if t==8{pps=au[a..b].to_vec();}}
  if !ns.iter().any(|x|x.0==5)||sps.is_empty()||pps.is_empty(){bail!("host H264 IDR/SPS/PPS missing")}
  let mut payload=Vec::new();payload.extend_from_slice(&sps);payload.extend_from_slice(&pps);
  for (t,a,b) in ns{if t!=7&&t!=8{payload.extend_from_slice(&au[a..b]);}}
  if payload.len()<1600{let n=1600-payload.len();payload.extend_from_slice(&[0,0,0,1,12]);payload.extend(std::iter::repeat_n(0xff,n));payload.push(0x80);}
  if payload.len()>13*wire::MAX_BODY{bail!("host H264 exceeds fragment profile")}
  out.push(Bytes::from(payload));
 }
 Ok(out)
}
#[derive(Clone,Debug,Default,Serialize)]
pub struct LiveStatus{pub requested_mode:u32,pub actual_mode:u32,pub reason:u32,pub pcm_level:u32,pub last_quality:Option<u32>,pub quality_blocks:[u64;6],pub audio_frames:u64,pub video_aus:u64,pub rtt_ms:f64,pub keyframe_requests:u64,pub completed:bool,pub video_stopped:bool}
#[derive(Clone,Debug,Serialize)]
pub struct Prepared{pub policy:OwnerPolicy,pub session:SessionMeta,pub host_pid:u32,pub viewer_pid:u32}
#[derive(Clone,Debug,Default,Serialize)]
pub struct HostReport{pub pcm_sha256:String,pub video_aus:u64,pub video_fragments:u64,pub max_fragments:u64,pub fixture_pcm_suppressed:u64,pub fixture_shadow_suppressed:u64,pub feedback_messages:u64,pub keyframe_requests:u64,
 pub pcm_generated:u64,pub pcm_submitted:u64,pub pcm_queue_evicted:u64,pub pcm_expired:u64,pub pcm_send_errors:u64,pub quinn_lost_packets:u64,pub sender_peak_pcm_queue:u64,
 pub capture_mode:u64,pub capture_acquired:u64,pub capture_mask:u64,pub capture_generation:u64,pub capture_stop_us:u64,pub capture_stop_verified:u64,pub capture_late_sent:u64,pub capture_video_purged:u64,}
#[derive(Clone,Debug,Serialize)]
pub struct DemoReport{
 pub prepared:Prepared,pub host:HostReport,pub receiver:receiver::RxStats,pub adapter_receiver:receiver::AdapterRxStats,pub dispatch:adapter::DispatchStats,
 pub viewer_pcm_sha256:String,pub exact_digest_match:bool,pub stale_epoch_rejected:bool,pub closed_handle_rejected:bool,
 pub quality:LiveStatus,pub status_history:Vec<[u32;3]>,pub child_exit_success:bool,
 pub media_eos_at_us:u64,pub late_collection_done_at_us:u64,
}
impl HostReport{
 fn wire(&self,digest:&[u8])->Vec<u8>{let mut b=Vec::from(b"END1".as_slice());b.extend_from_slice(digest);
  for n in [self.video_aus,self.video_fragments,self.max_fragments,self.fixture_pcm_suppressed,self.fixture_shadow_suppressed,self.feedback_messages,self.keyframe_requests,self.pcm_generated,self.pcm_submitted,self.pcm_queue_evicted,self.pcm_expired,self.pcm_send_errors,self.quinn_lost_packets,self.sender_peak_pcm_queue,self.capture_mode,self.capture_acquired,self.capture_mask,self.capture_generation,self.capture_stop_us,self.capture_stop_verified,self.capture_late_sent,self.capture_video_purged]{b.extend_from_slice(&n.to_le_bytes());}b}
 fn parse(b:&[u8;208])->Result<Self>{let mut v=Vec::new();for i in 0..22{v.push(u64::from_le_bytes(b[32+i*8..40+i*8].try_into()?));}
  Ok(Self{pcm_sha256:hex(&b[..32]),video_aus:v[0],video_fragments:v[1],max_fragments:v[2],fixture_pcm_suppressed:v[3],fixture_shadow_suppressed:v[4],feedback_messages:v[5],keyframe_requests:v[6],pcm_generated:v[7],pcm_submitted:v[8],pcm_queue_evicted:v[9],pcm_expired:v[10],pcm_send_errors:v[11],quinn_lost_packets:v[12],sender_peak_pcm_queue:v[13],capture_mode:v[14],capture_acquired:v[15],capture_mask:v[16],capture_generation:v[17],capture_stop_us:v[18],capture_stop_verified:v[19],capture_late_sent:v[20],capture_video_purged:v[21]})}
}
fn status_msg(mode:[u32;3])->Vec<u8>{let mut b=Vec::from(b"STS1".as_slice());for n in mode{b.extend_from_slice(&n.to_le_bytes());}b}
fn feedback_msg(f:Feedback)->Vec<u8>{let mut b=Vec::from(b"FEED".as_slice());for n in [f.late_pcm,f.concealed,f.playable,f.exact_pcm,f.video_bytes]{b.extend_from_slice(&n.to_le_bytes());}b}
fn parse_feedback(b:[u8;40])->Feedback{let n:[u64;5]=std::array::from_fn(|i|u64::from_le_bytes(b[i*8..i*8+8].try_into().unwrap()));
 Feedback{late_pcm:n[0],concealed:n[1],playable:n[2],exact_pcm:n[3],video_bytes:n[4]}}
async fn host_feedback(mut sr:quinn::RecvStream,s:Session,fb:Arc<Mutex<Feedback>>,n:Arc<AtomicU64>,keys:Arc<AtomicU64>)->Result<()>{
 let mut prior=Feedback::default();
 let until=Instant::now()+Duration::from_secs(u64::from(s.seconds)+5);
 loop{
  let mut tag=[0;4];tokio::time::timeout_at(until,sr.read_exact(&mut tag)).await??;
  if &tag==b"ACK!"{return Ok(())}
  if &tag==b"KEY!"{keys.fetch_add(1,Ordering::Relaxed);continue}
  if &tag!=b"FEED"{bail!("invalid feedback tag")}
  let mut body=[0;40];tokio::time::timeout_at(until,sr.read_exact(&mut body)).await??;let f=parse_feedback(body);
  if f.late_pcm<prior.late_pcm||f.concealed<prior.concealed||f.playable<prior.playable||f.exact_pcm<prior.exact_pcm||f.exact_pcm>f.playable||
   f.video_bytes<prior.video_bytes||f.played()>u64::from(s.count(Kind::Pcm))||f.video_bytes>u64::from(s.seconds*FPS)*13000{bail!("invalid feedback bounds")}
  prior=f;*fb.lock().unwrap()=f;n.fetch_add(1,Ordering::Relaxed);
 }
}
pub async fn host_from_pipe()->Result<()>{
 #[cfg(windows)]let _timer=Timer::new()?;
 let (policy,bundle)=recv_pipe(std::io::stdin().lock())?;
 let s=policy.session(OsRng.next_u64().max(1));s.static_validate()?;
 let capture_mode=crate::wgc_source::Mode::from_env()?;
 if capture_mode.is_some()&&!cfg!(windows){bail!("WGC is Windows-only; no synthetic fallback")}
 let mut capture=match capture_mode{Some(m)=>Some(crate::wgc_source::Source::start(m)?),None=>None};
 let video=if capture.is_none(){video_fixture(s.seconds*FPS)?}else{Vec::new()};
 let stimulus=Signal::new(s.rate,s.seconds);
 let mut enc=if s.mode.bitrate()>0{Some(ShadowEncoder::new(s.mode.bitrate())?)}else{None};
 let lookahead=enc.as_ref().map_or(0,|x|x.lookahead);
 let endpoint=quinn::Endpoint::server(auth::server_config_from_bundle(bundle,true)?,"127.0.0.1:0".parse()?)?;
 println!("READY {} {}",endpoint.local_addr()?.port(),std::process::id());std::io::stdout().flush()?;
 let server=timeout(CONTROL_TIMEOUT,async{endpoint.accept().await.ok_or_else(||anyhow!("no client"))?.await.map_err(anyhow::Error::from)}).await??;
 auth::verify(&server)?;
 if !server.remote_address().ip().is_loopback(){bail!("not loopback")}
 let (mut ss,mut sr)=timeout(CONTROL_TIMEOUT,server.accept_bi()).await??;ss.set_priority(100)?;
 let mut join=[0;4];timeout(CONTROL_TIMEOUT,sr.read_exact(&mut join)).await??;if &join!=b"JOIN"{bail!("join tag")}
 let offer=policy.offer(s.epoch,lookahead);ss.write_all(&offer).await?;
 let mut ack=[0;PROFILE];timeout(CONTROL_TIMEOUT,sr.read_exact(&mut ack)).await??;
 if ack!=offer{bail!("viewer attempted policy override")}
 let mut tag=[0;4];timeout(CONTROL_TIMEOUT,sr.read_exact(&mut tag)).await??;
 if &tag!=b"PLAY"{bail!("viewer not ready")}
 ss.write_all(b"GO!!").await?;
 let origin=Instant::now();let finish=u64::from(s.seconds)*1_000_000;
 let (stx,mut srx)=async_mpsc::channel::<Vec<u8>>(16);
 let control_writer=tokio::spawn(async move{while let Some(b)=srx.recv().await{ss.write_all(&b).await?;}ss.finish()?;Ok::<_,anyhow::Error>(())});
 let fb=Arc::new(Mutex::new(Feedback::default()));let feedback_count=Arc::new(AtomicU64::new(0));let keys=Arc::new(AtomicU64::new(0));
 let feedback_task=tokio::spawn(host_feedback(sr,s,fb.clone(),feedback_count.clone(),keys.clone()));
 let mut ctl=Controller::new(s.rate,s.mode);let mut queue=Queue::new(ctl.video_bps,s.mode.guarded()).strict_loopback_catchup();
 let mut pcm_seq=0u32;let mut opus_seq=0u32;let mut vid_seq=0u32;let mut frame_seq=0u32;
 let mut next_rate=250000u64;let mut next_tick=origin;
 let mut host=HostReport::default();host.capture_mode=capture_mode.map_or(0,|m|m.code());let mut digest=Context::new(&SHA256);
 let mut admitted=vec![0u64];let mut last=[adapter::ACTUAL_PCM,adapter::REASON_POLICY,4];
 loop{
  sleep_until(next_tick).await;
  let now=origin.elapsed().as_micros() as u64;
  if capture_mode.is_some_and(|m|m!=crate::wgc_source::Mode::Live)&&now>=2_500_000&&host.capture_stop_us==0{
   capture.as_mut().unwrap().disable();host.capture_stop_us=now;
   host.capture_video_purged+=queue.discard_video();
   let mut stop=Vec::from(b"VEND".as_slice());stop.extend_from_slice(&s.epoch.to_le_bytes());
   stx.try_send(stop).map_err(|_|anyhow!("bounded capture stop control"))?;
  }
  if let Some(c)=&capture{let x=c.state.lock().unwrap();if let Some(e)=&x.failure{bail!("scoped WGC source failed: {e}")}}
  if now>=next_rate&&now<=finish{
   let st=server.stats().path;let f=*fb.lock().unwrap();
   let through=f.played().min((admitted.len()-1) as u64) as usize;
   let a=AdmissionFeedback{next_seq:pcm_seq,total_admitted:*admitted.last().unwrap(),admitted_through_played:admitted[through]};
   ctl.update(now,PathFeedback{cwnd:st.cwnd,rtt_us:st.rtt.as_micros() as u64,lost:st.lost_packets},f,&queue.stats,a);
   queue.set_video(ctl.video_bps);queue.set_primary(ctl.primary_enabled);
   if policy.hybrid{
    let next=match ctl.phase{
     GuardPhase::Full=>[adapter::ACTUAL_PCM,if ctl.full_recoveries>0{adapter::REASON_RECOVERED}else{adapter::REASON_POLICY},4],
     GuardPhase::Fallback=>[adapter::ACTUAL_OPUS,adapter::REASON_CONGESTION,0],
     GuardPhase::Probe=>[adapter::ACTUAL_PROBE,adapter::REASON_PROBE,u32::from(ctl.primary_level)]};
    if next!=last{stx.try_send(status_msg(next)).map_err(|_|anyhow!("bounded status queue full"))?;last=next;}
   }
   next_rate=now+250000;
  }
  while pcm_seq<s.count(Kind::Pcm)&&s.stamp(Kind::Pcm,pcm_seq,pcm_seq)<=now{
   let body=stimulus.pcm(pcm_seq);digest.update(&body);let intent=ctl.should_admit(pcm_seq);
   admitted.push(*admitted.last().unwrap()+u64::from(intent));
   let stamp=s.stamp(Kind::Pcm,pcm_seq,pcm_seq);
   // Explicit host-side omission fixture, NOT reported as network loss.
   let omit=policy.impair&&(1_400_000..1_850_000).contains(&stamp)&&intent;
   if omit{host.fixture_pcm_suppressed+=1;}
   queue.enqueue_audio(wire::make(s,Kind::Pcm,pcm_seq,pcm_seq,0,1,&body),intent&&!omit);pcm_seq+=1;
  }
  if let Some(e)=enc.as_mut(){while opus_seq<s.count(Kind::Opus)&&s.stamp(Kind::Opus,opus_seq,opus_seq)<=now{
   let body=e.encode(&stimulus,opus_seq)?;let stamp=s.stamp(Kind::Opus,opus_seq,opus_seq);
   let omit=policy.impair&&(1_550_000..1_850_000).contains(&stamp);
   if omit{host.fixture_shadow_suppressed+=1;}
   queue.enqueue_audio(wire::make(s,Kind::Opus,opus_seq,opus_seq,0,1,&body),!omit);opus_seq+=1;
  }}
  while frame_seq<s.seconds*FPS&&s.stamp(Kind::Video,vid_seq,frame_seq)<=now{
   let captured=if let Some(c)=&capture{let x=c.state.lock().unwrap();if x.fresh(){ x.latest.clone() }else{None}}else{Some(video[frame_seq as usize].clone())};
   let Some(au)=captured else{frame_seq+=1;continue};
   let frags=au.len().div_ceil(wire::MAX_BODY) as u16;
   host.max_fragments=host.max_fragments.max(u64::from(frags));let mut group=Vec::with_capacity(frags as usize);
   for (frag,body) in au.chunks(wire::MAX_BODY).enumerate(){group.push(wire::make(s,Kind::Video,vid_seq,frame_seq,frag as u16,frags,body));vid_seq+=1;}
   host.video_aus+=1;host.video_fragments+=u64::from(frags);queue.enqueue_video(group);frame_seq+=1;
  }
  for _ in 0..12{let Some(p)=queue.poll(now,server.datagram_send_buffer_space())else{break};
   if p.kind==Kind::Video{if let Some(c)=&capture{let x=c.state.lock().unwrap();
    if !x.fresh(){host.capture_video_purged+=1+queue.discard_video();continue}
    let ok=server.send_datagram(p.data.clone()).is_ok();if ok&&host.capture_stop_us>0{host.capture_late_sent+=1}queue.account(&p,now,ok);continue
   }}
   let ok=server.send_datagram(p.data.clone()).is_ok();queue.account(&p,now,ok); }
  if now>=finish+140000&&queue.empty(){break}
  if now>finish+300000{bail!("bounded host send drain")}
  next_tick+=Duration::from_millis(1);if next_tick<Instant::now(){next_tick=Instant::now()+Duration::from_millis(1);}
 }
 if pcm_seq!=s.count(Kind::Pcm)||frame_seq!=s.seconds*FPS||host.max_fragments<2{bail!("host frame generation invariant")}
 if let Some(c)=capture.as_mut(){
  if host.capture_stop_us==0{host.capture_stop_us=origin.elapsed().as_micros() as u64;}
  c.finish()?;let x=c.state.lock().unwrap();host.capture_acquired=x.acquired;host.capture_mask=u64::from(x.mask);host.capture_generation=x.generation;
  host.capture_stop_verified=u64::from(x.stop_verified);if host.capture_late_sent!=0{bail!("video sent after scope revoke")}
 }
 host.feedback_messages=feedback_count.load(Ordering::Relaxed);host.keyframe_requests=keys.load(Ordering::Relaxed);
 host.pcm_generated=queue.stats.generated[0];host.pcm_submitted=queue.stats.submitted[0];host.pcm_queue_evicted=queue.stats.evicted[0];host.pcm_expired=queue.stats.expired[0];host.pcm_send_errors=queue.stats.errors[0];host.quinn_lost_packets=server.stats().path.lost_packets;host.sender_peak_pcm_queue=queue.stats.peak_queues[0] as u64;
 let digest=digest.finish();eprintln!("localhost host sender stats: {:?}, quinn lost {}",queue.stats,host.quinn_lost_packets);stx.send(host.wire(digest.as_ref())).await?;drop(stx);
 timeout(Duration::from_secs(3),control_writer).await???;
 timeout(Duration::from_secs(4),feedback_task).await???;
 server.close(0u32.into(),b"loopback host complete");endpoint.wait_idle().await;
 Ok(())
}
#[derive(Clone)]
struct Shared{status:Arc<Mutex<LiveStatus>>,history:Arc<Mutex<Vec<[u32;3]>>>,digest:Arc<Mutex<Option<String>>>}
struct HashSink{inner:Box<dyn MediaSink>,shared:Shared,digest:Option<Context>}
impl MediaSink for HashSink{
 fn begin(&mut self,s:&SessionMeta)->SinkStatus{let mut x=self.shared.status.lock().unwrap();x.requested_mode=s.requested_room_mode;x.actual_mode=s.initial_actual_mode;x.reason=s.initial_reason;x.pcm_level=4;
  self.shared.history.lock().unwrap().push([x.actual_mode,x.reason,x.pcm_level]);drop(x);self.inner.begin(s)}
 fn audio(&mut self,m:&AudioMeta,d:&[u8])->SinkStatus{
  let r=self.inner.audio(m,d);if matches!(r,SinkStatus::Accepted|SinkStatus::AcceptedEvicted){
   self.digest.as_mut().unwrap().update(d);let mut x=self.shared.status.lock().unwrap();x.last_quality=Some(m.quality);x.quality_blocks[m.quality as usize]+=1;x.audio_frames+=u64::from(m.frame_count);}
  r
 }
 fn video(&mut self,m:&VideoMeta,d:&[u8])->SinkStatus{let r=self.inner.video(m,d);if matches!(r,SinkStatus::Accepted|SinkStatus::AcceptedEvicted){self.shared.status.lock().unwrap().video_aus+=1;}r}
 fn status(&mut self,m:&StatusMeta)->SinkStatus{let mut x=self.shared.status.lock().unwrap();x.actual_mode=m.actual_mode;x.reason=m.reason;x.pcm_level=m.pcm_level;
  self.shared.history.lock().unwrap().push([m.actual_mode,m.reason,m.pcm_level]);drop(x);self.inner.status(m)}
 fn end(&mut self,s:&SessionMeta,r:u32)->SinkStatus{*self.shared.digest.lock().unwrap()=Some(hex(self.digest.take().unwrap().finish().as_ref()));self.inner.end(s,r)}
}
async fn viewer_status(mut cr:quinn::RecvStream,h:adapter::Handle,shared:Shared)->Result<HostReport>{
 loop{
  let mut tag=[0;4];cr.read_exact(&mut tag).await?;
  match &tag{
   b"STS1"=>{let mut b=[0;12];cr.read_exact(&mut b).await?;let n:[u32;3]=std::array::from_fn(|i|u32::from_le_bytes(b[i*4..i*4+4].try_into().unwrap()));
    let m=StatusMeta::new(h.meta(),n[0],n[1],n[2]);
    // Late reliable statuses may finish during network telemetry collection
    // after media EOS. Validate against owner policy even then, but no more
    // callbacks may run after the dispatcher has joined.
    if !m.valid(h.meta())||!matches!(h.push_status(m),PushResult::Accepted|PushResult::Closed){bail!("unauthorized status")}}
   b"VEND"=>{let mut ep=[0;8];cr.read_exact(&mut ep).await?;if u64::from_le_bytes(ep)!=h.meta().epoch||!h.stop_video(){bail!("stale or duplicate video revoke")}
    // Published only after authenticated epoch verification and the callback
    // dispatch gate closes. The UI owner polls this terminal track state.
    shared.status.lock().unwrap().video_stopped=true;}
   b"END1"=>{let mut b=[0;208];cr.read_exact(&mut b).await?;return HostReport::parse(&b)}
   _=>bail!("unknown host reliable status")
  }
 }
}
async fn viewer_feedback(mut cs:quinn::SendStream,rx:receiver::SharedRx,conn:quinn::Connection,shared:Shared,keys:Arc<AtomicU64>,mut done:oneshot::Receiver<()>)->Result<()>{
 let mut last_key=0;
 loop{
  tokio::select!{
   _=&mut done=>{cs.write_all(b"ACK!").await?;cs.finish()?;return Ok(())}
   _=sleep(Duration::from_millis(50))=>{
    let fb=rx.lock().unwrap().feedback();cs.write_all(&feedback_msg(fb)).await?;
    let count=keys.load(Ordering::Relaxed);if count>last_key{cs.write_all(b"KEY!").await?;last_key=count;}
    let mut x=shared.status.lock().unwrap();x.rtt_ms=conn.stats().path.rtt.as_secs_f64()*1000.0;x.keyframe_requests=count;
   }
  }
 }
}
pub type Factory=Box<dyn FnOnce(SessionMeta)->Box<dyn MediaSink>+Send+'static>;
pub struct DemoHandle{
 ready:mpsc::Receiver<Result<Prepared,String>>,start:Option<oneshot::Sender<Factory>>,cancel:Arc<AtomicBool>,keys:Arc<AtomicU64>,
 shared:Shared,result:Arc<Mutex<Option<Result<DemoReport,String>>>>,worker:Option<JoinHandle<()>>,
}
impl DemoHandle{
 pub fn launch(path:PathBuf,policy:OwnerPolicy,generation:u64,prior:Option<(u64,u64)>)->Result<Self>{
  policy.validate()?;if generation==0{bail!("invalid generation")}
  let (rtx,ready)=mpsc::sync_channel(1);let (tx,rx)=oneshot::channel();let cancel=Arc::new(AtomicBool::new(false));let keys=Arc::new(AtomicU64::new(0));
  let shared=Shared{status:Arc::new(Mutex::new(LiveStatus::default())),history:Arc::new(Mutex::new(Vec::new())),digest:Arc::new(Mutex::new(None))};
  let result=Arc::new(Mutex::new(None));let c=cancel.clone();let sh=shared.clone();let out=result.clone();let k=keys.clone();
  let worker=thread::Builder::new().name("localhost-quic-viewer".into()).spawn(move||{
   let run=(||->Result<DemoReport>{
    #[cfg(windows)]let _timer=Timer::new()?;
    let mat=auth::Material::new()?;let (mut child,addr)=launch_child(path,policy,&mat,&c)?;let pid=child.0.id();
    let rt=tokio::runtime::Builder::new_multi_thread().worker_threads(3).enable_all().build()?;
    let rr=rt.block_on(async{
     tokio::select!{
      r=timeout(Duration::from_secs(u64::from(policy.seconds)+25),viewer_session(mat,addr,pid,policy,generation,prior,rtx.clone(),rx,sh.clone(),k))=>r?,
      _=async{while !c.load(Ordering::Acquire){sleep(Duration::from_millis(20)).await;}}=>Err(anyhow!("localhost viewer cancelled")),
     }
    });
    let mut r=rr?;
    // Host received ordered finish ACK; wait bounded for child normal exit.
    let start=std::time::Instant::now();loop{if let Some(status)=child.0.try_wait()?{r.child_exit_success=status.success();break}
     if start.elapsed()>Duration::from_secs(3){bail!("child failed to stop after ACK")}thread::sleep(Duration::from_millis(10));}
    if !r.child_exit_success{bail!("host child nonzero exit")}Ok(r)
   })();
   let r=run.map_err(|e|format!("{e:#}"));if let Err(ref err)=r{let _=rtx.try_send(Err(err.clone()));}
   sh.status.lock().unwrap().completed=true;*out.lock().unwrap()=Some(r);
  })?;
  Ok(Self{ready,start:Some(tx),cancel,keys,shared,result,worker:Some(worker)})
 }
 pub fn try_ready(&self)->Option<Result<Prepared,String>>{self.ready.try_recv().ok()}
 pub fn authorize_ready(&mut self,factory:Factory)->Result<()>{self.start.take().ok_or_else(||anyhow!("already authorized"))?.send(factory).map_err(|_|anyhow!("viewer preflight stopped"))}
 pub fn status(&self)->LiveStatus{self.shared.status.lock().unwrap().clone()}
 pub fn request_keyframe(&self){self.keys.fetch_add(1,Ordering::Relaxed);}
 pub fn result(&self)->Option<Result<DemoReport,String>>{self.result.lock().unwrap().clone()}
 pub fn stop(&mut self){self.cancel.store(true,Ordering::Release);self.start.take();if let Some(t)=self.worker.take(){let _=t.join();}}
}
impl Drop for DemoHandle{fn drop(&mut self){self.stop();}}
async fn viewer_session(mat:auth::Material,addr:std::net::SocketAddr,pid:u32,policy:OwnerPolicy,generation:u64,prior:Option<(u64,u64)>,ready:mpsc::SyncSender<Result<Prepared,String>>,start:oneshot::Receiver<Factory>,shared:Shared,keys:Arc<AtomicU64>)->Result<DemoReport>{
 if !addr.ip().is_loopback(){bail!("non-loopback forbidden")}
 let mut endpoint=quinn::Endpoint::client("127.0.0.1:0".parse()?)?;endpoint.set_default_client_config(mat.client_config(Some(&mat),true)?);
 let client=timeout(CONTROL_TIMEOUT,endpoint.connect(addr,auth::NAME)?).await??;auth::verify(&client)?;
 let (mut cs,mut cr)=client.open_bi().await?;cs.set_priority(100)?;cs.write_all(b"JOIN").await?;
 let mut offer=[0;PROFILE];timeout(CONTROL_TIMEOUT,cr.read_exact(&mut offer)).await??;
 let (epoch,lookahead)=policy.parse_offer(offer)?;if prior.is_some_and(|(_,e)|e==epoch){bail!("replayed host epoch")}
 let meta=policy.meta(generation,epoch);let prepared=Prepared{policy,session:meta,host_pid:pid,viewer_pid:std::process::id()};
 ready.send(Ok(prepared.clone())).map_err(|_|anyhow!("UI no longer waiting"))?;
 // UI owner configures renderer for this verified profile THEN supplies sink.
 let f=timeout(CONTROL_TIMEOUT,start).await??;let sh=shared.clone();
 let mut dispatcher=Dispatcher::new_with_limits(meta,adapter::DispatchLimits::localhost_catchup(),move||Box::new(HashSink{inner:f(meta),shared:sh,digest:Some(Context::new(&SHA256))})).map_err(|e|anyhow!(e))?;
 let h=dispatcher.handle();let mut stale=false;
 if let Some((g,e))=prior{let mut a=AudioMeta::new(meta,0,0,PCM_FRAMES as u32,0,Quality::Direct);a.generation=g;a.epoch=e;
  let stale_audio=h.push_audio(a,vec![0;PCM_FRAMES*4])==PushResult::Stale;
  let mut v=VideoMeta::new(meta,0,0,true,true);v.generation=g;v.epoch=e;
  let stale_video=h.push_video(v,vec![0,0,0,1,5,0x80])==PushResult::Stale;
  stale=stale_audio&&stale_video;if !stale{bail!("stale audio or video generation accepted")}}
 let s=policy.session(epoch);
 let mut rx=receiver::Receiver::new_network(s,lookahead)?;rx.attach_network_adapter(h.clone());let rx=Arc::new(Mutex::new(rx));
 // Authorization only after renderer ready, Dispatcher::begin accepted, and
 // no early media. A viewer cannot change host policy during ACK.
 if timeout(Duration::from_millis(40),client.read_datagram()).await.is_ok(){bail!("media before UI readiness")}
 cs.write_all(&offer).await?;cs.write_all(b"PLAY").await?;let mut go=[0;4];timeout(CONTROL_TIMEOUT,cr.read_exact(&mut go)).await??;if &go!=b"GO!!"{bail!("host GO tag")}
 let origin=Instant::now();
 let recv=tokio::spawn(receiver::receive(client.clone(),rx.clone(),origin,origin+Duration::from_secs(u64::from(s.seconds))+Duration::from_millis(350)));
 let play=tokio::spawn(receiver::play(rx.clone(),s,origin));let status=tokio::spawn(viewer_status(cr,h.clone(),shared.clone()));
 let (done_tx,done_rx)=oneshot::channel();let fb=tokio::spawn(viewer_feedback(cs,rx.clone(),client.clone(),shared.clone(),keys,done_rx));
 play.await??;
 // End the renderer media stream at its last scheduled deadline, NOT the
 // later datagram observation/control deadline. Otherwise a drained audio
 // ring reports artificial steady-state underruns while waiting for stats.
 rx.lock().unwrap().finish_playout()?;
 let _=dispatcher.stop(0);
 let media_eos_at_us=origin.elapsed().as_micros() as u64;
 let closed_audio=h.push_audio(AudioMeta::new(meta,0,0,PCM_FRAMES as u32,0,Quality::Direct),vec![0;PCM_FRAMES*4])==PushResult::Closed;
 let closed_video=h.push_video(VideoMeta::new(meta,0,0,true,true),vec![0,0,0,1,5,0x80])==PushResult::Closed;
 let closed=closed_audio&&closed_video;
 recv.await?;let host=timeout(Duration::from_secs(3),status).await???;
 let (stats,adapter_rx)={let mut r=rx.lock().unwrap();(r.finish([NONE;2])?,r.adapter_stats().ok_or_else(||anyhow!("network adapter stats"))?)};
 let late_collection_done_at_us=origin.elapsed().as_micros() as u64;
 let _=done_tx.send(());timeout(Duration::from_secs(3),fb).await???;
 let digest=shared.digest.lock().unwrap().clone().ok_or_else(||anyhow!("callback digest missing"))?;
 let dispatch=h.stats();let mut quality=shared.status.lock().unwrap().clone();quality.completed=true;let history=shared.history.lock().unwrap().clone();
 if dispatch.sequence_errors!=0||dispatch.invalid_metadata!=0||stats.invalid!=0||stats.replay!=0||!closed||dispatch.began!=1||dispatch.ended!=1||
  dispatch.accepted_audio+dispatch.queue_dropped_audio+dispatch.sink_rejected_audio!=u64::from(s.count(Kind::Pcm))||host.max_fragments<2{bail!("transport integration metadata/lifecycle invariant")}
 let exact_digest_match=digest==host.pcm_sha256;
 if !policy.impair&&(!exact_digest_match||quality.quality_blocks[0]!=u64::from(s.count(Kind::Pcm))){bail!("clean localhost PCM digest mismatch: qualities={:?}, received={:?}, late={}, direct={}, dispatch accepted={}, expected={}, video={}, host digest={}, viewer digest={}",quality.quality_blocks,stats.exact_received,stats.late_pcm,stats.direct_blocks,dispatch.accepted_audio,s.count(Kind::Pcm),dispatch.accepted_video,host.pcm_sha256,digest)}
 if policy.impair&&(host.fixture_pcm_suppressed==0||host.fixture_shadow_suppressed==0||quality.quality_blocks[2]==0||quality.quality_blocks[3]+quality.quality_blocks[4]+quality.quality_blocks[5]==0){bail!("impairment did not exercise actual repair/concealment")}
 Ok(DemoReport{prepared,host,receiver:stats,adapter_receiver:adapter_rx,dispatch,viewer_pcm_sha256:digest,exact_digest_match,stale_epoch_rejected:stale,closed_handle_rejected:closed,quality,status_history:history,child_exit_success:false,media_eos_at_us,late_collection_done_at_us})
}
#[cfg(test)]mod tests{
 use super::*;
 #[test]fn owner_offer_is_exact_and_consent_cannot_be_substituted(){
  let p=OwnerPolicy{sample_rate:44100,hybrid:true,seconds:4,impair:true};let b=p.offer(17,120);assert_eq!(p.parse_offer(b).unwrap(),(17,120));
  for i in [8,12,14,28,40,44,45,46]{let mut x=b;x[i]^=1;assert!(p.parse_offer(x).is_err(),"field {i}");}
 }
 #[test]fn generated_h264_exercises_fragmentation(){
  let au=video_fixture(4).unwrap();for a in au{assert!(a.len()>1000);let t=nals(&a);assert!(t.iter().any(|x|x.0==5)&&t.iter().any(|x|x.0==7)&&t.iter().any(|x|x.0==8));}
 }
}

