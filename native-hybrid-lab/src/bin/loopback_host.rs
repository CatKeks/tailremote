// SPDX-License-Identifier: AGPL-3.0-or-later
fn main(){
 if std::env::args().skip(1).collect::<Vec<_>>()!=["--internal-pipe"]{
  eprintln!("Internal localhost synthetic fixture; launch from Studio shell. No external host mode.");
  std::process::exit(2);
 }
 let rt=tokio::runtime::Builder::new_multi_thread().worker_threads(3).enable_all().build().expect("bounded host runtime");
 if let Err(e)=rt.block_on(tailremote_hybrid_pcm_lab::loopback::host_from_pipe()){
  eprintln!("localhost synthetic host failed: {e:#}");std::process::exit(1);
 }
}
