// SPDX-License-Identifier: AGPL-3.0-or-later
//! Synthetic-only WGC/MF helper process. No caller-supplied HWND/path.
//! A one-slot cache is populated exclusively by actual scoped WGC/MF IDRs.
//! The sender gate is held across video datagram submission. Revoking clears
//! both the cache and admission before the helper confirms capture teardown.
use anyhow::{anyhow,bail,Result};
use bytes::Bytes;
use std::{io::{Read,Write},process::{Child,Command,Stdio},sync::{Arc,Mutex},thread::{self,JoinHandle},time::{Duration,Instant}};
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Mode { Live, Revoke, Close }
impl Mode {
 pub fn from_env()->Result<Option<Self>>{
  Ok(match std::env::var("TAILREMOTE_WGC_SELFTEST"){
   Err(std::env::VarError::NotPresent)=>None,
   Ok(x) if x=="live"=>Some(Self::Live),
   Ok(x) if x=="revoke"=>Some(Self::Revoke),
   Ok(x) if x=="close"=>Some(Self::Close),
   _=>bail!("invalid explicit synthetic WGC mode"),
  })
 }
 pub fn code(self)->u64{match self{Self::Live=>1,Self::Revoke=>2,Self::Close=>3}}
 pub fn command(self)->u8{if self==Self::Close{b'C'}else{b'R'}}
}
#[derive(Default)]
pub struct State{
 pub active:bool,pub stopping:bool,pub latest:Option<Bytes>,latest_when:Option<Instant>,
 pub generation:u64,pub sequence:u64,pub timestamp:u64,pub acquired:u64,
 pub mask:u32,pub stop_verified:bool,pub failure:Option<String>,
}
impl State{
 // A still-open local fixture is not permission to replay an indefinitely
 // stale image if its helper becomes blocked. On timeout, drop video rather
 // than fill gaps with synthetic substitutes or another source.
 pub fn fresh(&self)->bool{self.active&&!self.stopping&&self.latest_when.is_some_and(|t|t.elapsed()<=Duration::from_millis(650))}
}
struct ChildGuard(Child);
impl Drop for ChildGuard{fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}}
fn get_u32(r:&mut impl Read)->Result<u32>{let mut b=[0;4];r.read_exact(&mut b)?;Ok(u32::from_le_bytes(b))}
fn get_u64(r:&mut impl Read)->Result<u64>{let mut b=[0;8];r.read_exact(&mut b)?;Ok(u64::from_le_bytes(b))}
fn get_tag(r:&mut impl Read)->Result<[u8;4]>{let mut b=[0;4];r.read_exact(&mut b)?;Ok(b)}
fn nal_exists(data:&[u8],ty:u8)->bool{
 for i in 0..data.len().saturating_sub(3){
  let rest=&data[i..];
  if rest.starts_with(&[0,0,1])&&rest[3]&31==ty{return true}
  if rest.len()>=5&&rest.starts_with(&[0,0,0,1])&&rest[4]&31==ty{return true}
 }false
}
fn perform(mode:Mode,shared:&Arc<Mutex<State>>)->Result<()>{
 let path=std::env::current_exe()?.with_file_name("tailremote-wgc-mf-helper.exe");
 let mut c=ChildGuard(Command::new(path).arg("--synthetic-only").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn()?);
 let mut tx=c.0.stdin.take().ok_or_else(||anyhow!("WGC helper stdin"))?;
 let mut rx=c.0.stdout.take().ok_or_else(||anyhow!("WGC helper stdout"))?;
 let mut n=0u32;
 let mut generation=0u64;let mut seq=0u64;let mut timestamp=0u64;
 let mut mask=0u32;
 loop{
  if shared.lock().unwrap().stopping{break}
  let cmd=if n%2==0{b'A'}else{b'B'};
  tx.write_all(&[cmd])?;tx.flush()?;
  if get_tag(&mut rx)?!=*b"FRM1"{bail!("WGC helper did not produce an authorized capture AU")}
  let g=get_u64(&mut rx)?;let s=get_u64(&mut rx)?;let t=get_u64(&mut rx)?;
  let pattern=get_u32(&mut rx)?;let length=get_u32(&mut rx)? as usize;
  if g==0||(generation!=0&&generation!=g)||s<=seq||t<=timestamp||pattern!=(if cmd==b'A'{1}else{2})||
    !(1001..=13000).contains(&length){bail!("invalid WGC/MF fixture metadata")}
  let mut au=vec![0;length];rx.read_exact(&mut au)?;
  if ![5,7,8].into_iter().all(|q|nal_exists(&au,q)){bail!("MF encoded AU not independent Annex-B IDR")}
  generation=g;seq=s;timestamp=t;n+=1;mask|=pattern;
  {
   let mut x=shared.lock().unwrap();x.acquired=u64::from(n);x.generation=g;x.sequence=s;x.timestamp=t;x.mask=mask;
   if x.stopping{break}
   x.active=true;x.latest=Some(Bytes::from(au));x.latest_when=Some(Instant::now());
  }
  let until=Instant::now()+Duration::from_millis(180);
  while Instant::now()<until&&!shared.lock().unwrap().stopping{thread::sleep(Duration::from_millis(10));}
 }
 // No publication is possible past the shared gate. Verify actual scoped
 // teardown and try to request another capture (must return DENY).
 tx.write_all(&[mode.command()])?;tx.flush()?;
 if get_tag(&mut rx)?!=*b"STOP"||get_u64(&mut rx)?!=generation||get_u32(&mut rx)?!=n||get_u32(&mut rx)?!=mask{
  bail!("helper teardown generation or counts")
 }
 tx.write_all(b"A")?;tx.flush()?;
 if get_tag(&mut rx)?!=*b"DENY"{bail!("capture payload emitted after stop")}
 tx.write_all(b"Q")?;tx.flush()?;drop(tx);
 if !c.0.wait()?.success()||n<2||mask!=3{bail!("helper failed lifecycle/pixel gates")}
 shared.lock().unwrap().stop_verified=true;
 Ok(())
}
pub struct Source{pub state:Arc<Mutex<State>>,thread:Option<JoinHandle<()>>}
impl Source{
 pub fn start(mode:Mode)->Result<Self>{
  let state=Arc::new(Mutex::new(State::default()));let shared=state.clone();
  let worker=thread::Builder::new().name("wgc-mf-fixture-reader".into()).spawn(move||{
   if let Err(e)=perform(mode,&shared){
    let mut x=shared.lock().unwrap();x.active=false;x.latest=None;x.latest_when=None;x.failure=Some(format!("{e:#}"));
   }
  })?;
  let mut source=Self{state,thread:Some(worker)};
  let deadline=Instant::now()+Duration::from_secs(8);
  loop {
   {
    let x=source.state.lock().unwrap();
    if let Some(e)=&x.failure{bail!("WGC helper preflight: {e}")}
    if x.fresh()&&x.latest.is_some(){break}
   }
   if Instant::now()>deadline{source.disable();bail!("WGC fixture preflight timeout")}
   thread::sleep(Duration::from_millis(10));
  }
  Ok(source)
 }
 pub fn disable(&mut self){
  let mut x=self.state.lock().unwrap();x.stopping=true;x.active=false;x.latest=None;x.latest_when=None;
 }
 pub fn finish(&mut self)->Result<()>{
  self.disable();
  if let Some(t)=self.thread.take(){if t.join().is_err(){bail!("WGC helper reader panic")}}
  let x=self.state.lock().unwrap();
  if let Some(e)=&x.failure{bail!("WGC helper failure: {e}")}
  if !x.stop_verified||x.mask!=3||x.acquired<2||x.active||x.latest.is_some(){bail!("WGC source teardown invariant")}
  Ok(())
 }
}
impl Drop for Source{fn drop(&mut self){self.disable();if let Some(t)=self.thread.take(){let _=t.join();}}}
