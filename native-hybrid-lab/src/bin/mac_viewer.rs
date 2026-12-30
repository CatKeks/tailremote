// SPDX-License-Identifier: AGPL-3.0-or-later
//! Device-free native Mac receiver test. Hosts/sinks are synthetic; do not
//! present this as a remote connection, microphone or playback-device test.
#[cfg(target_os = "macos")]
mod mac {
    use anyhow::{anyhow,bail,ensure,Result};
    use serde::Serialize;
    use std::{ffi::{c_void,CString,c_char},path::{Path,PathBuf},os::unix::ffi::OsStrExt,
        ptr,sync::{Arc,Mutex},thread,time::{Duration,Instant}};
    use tailremote_hybrid_pcm_lab::{adapter::{AudioMeta,VideoMeta,SessionMeta,MediaSink,SinkStatus},
        loopback::{DemoHandle,DemoReport,OwnerPolicy}};
    #[repr(C)]
    #[derive(Debug,Default,Clone,Copy,Serialize)]
    struct NativeReport {
        accepted_frames:u64, rendered_frames:u64, callback_frames:u64, underrun_frames:u64,
        underrun_events:u64, peak_audio_frames:u64, audio_overflows:u64, accepted_audio_hash:u64,
        rendered_audio_hash:u64, render_calls:u64, max_audio_late_us:u64, accepted_video:u64,
        decoded_video:u64, drawn_video:u64, video_overflows:u64, peak_video_queue:u64,
        max_av_skew_us:u64, pixel_hash:u64, changed_frames:u64, failures:u64,
        max_decode_us:u64, max_draw_us:u64, peak_decoded_queue:u64, decoder_prime_us:u64, decoder_sessions:u64,
    }
    #[link(name="trv_mac_native",kind="static")]
    #[link(name="c++")]
    #[link(name="VideoToolbox",kind="framework")]
    #[link(name="CoreMedia",kind="framework")]
    #[link(name="CoreVideo",kind="framework")]
    #[link(name="CoreFoundation",kind="framework")]
    #[link(name="CoreGraphics",kind="framework")]
    #[link(name="AudioToolbox",kind="framework")]
    #[link(name="AudioUnit",kind="framework")]
    extern "C" {
        fn trv_mac_create(rate:u32,width:u32,height:u32,total:u64,path:*const c_char,prime:*const u8,prime_len:usize)->*mut c_void;
        fn trv_mac_audio(s:*mut c_void,p:*const u8,n:usize,pos:u64)->i32;
        fn trv_mac_video(s:*mut c_void,p:*const u8,n:usize,seq:u64,pts:u64)->i32;
        fn trv_mac_finish(s:*mut c_void,result:*mut NativeReport)->i32;
        fn trv_mac_destroy(s:*mut c_void);
    }
    struct Sink {
        result:Arc<Mutex<Option<NativeReport>>>,
        artifact:CString,
        context:*mut c_void,
        prime:Vec<u8>,
    }
    impl Drop for Sink {
        fn drop(&mut self) {
            if !self.context.is_null(){unsafe {trv_mac_destroy(self.context)}}
        }
    }
    impl MediaSink for Sink {
        fn begin(&mut self,s:&SessionMeta)->SinkStatus {
            if !self.context.is_null(){return SinkStatus::Rejected}
            self.context=unsafe {trv_mac_create(s.sample_rate,s.width,s.height,s.total_audio_frames,self.artifact.as_ptr(),self.prime.as_ptr(),self.prime.len())};
            if self.context.is_null(){SinkStatus::Rejected}else{SinkStatus::Accepted}
        }
        fn audio(&mut self,m:&AudioMeta,d:&[u8])->SinkStatus {
            SinkStatus::from_code(unsafe {trv_mac_audio(self.context,d.as_ptr(),d.len(),m.sample_position)})
        }
        fn video(&mut self,m:&VideoMeta,d:&[u8])->SinkStatus {
            let Ok(pts)=u64::try_from(m.pts_us)else{return SinkStatus::Rejected};
            SinkStatus::from_code(unsafe {trv_mac_video(self.context,d.as_ptr(),d.len(),m.sequence,pts)})
        }
        fn end(&mut self,_:&SessionMeta,_:u32)->SinkStatus {
            let mut r=NativeReport::default();
            let code=unsafe {trv_mac_finish(self.context,&mut r)};
            *self.result.lock().unwrap()=Some(r);
            SinkStatus::from_code(code)
        }
    }
    fn independent_prime()->Result<Vec<u8>> {
        // Decoder initialization only: an isolated, uniformly grey picture.
        // Deliberately not the host's moving-band reference media or a source oracle.
        use openh264::{OpenH264API,encoder::{Encoder,EncoderConfig,BitRate,FrameRate,IntraFramePeriod,Profile},
            formats::{RgbSliceU8,YUVBuffer}};
        let cfg=EncoderConfig::new().bitrate(BitRate::from_bps(700_000)).max_frame_rate(FrameRate::from_hz(30.))
            .skip_frames(false).intra_frame_period(IntraFramePeriod::from_num_frames(1)).profile(Profile::Baseline).num_threads(1);
        let mut enc=Encoder::with_api_config(OpenH264API::from_source(),cfg).map_err(|e|anyhow!("{e:?}"))?;
        let grey=vec![112u8;320*240*3];
        let yuv=YUVBuffer::from_rgb_source(RgbSliceU8::new(&grey,(320,240)));
        Ok(enc.encode(&yuv).map_err(|e|anyhow!("{e:?}"))?.to_vec())
    }
    #[derive(Serialize)]
    struct Report { transport:DemoReport, native:NativeReport, output:&'static str }
    fn run(host:&Path,report_dir:&Path,name:&str,policy:OwnerPolicy,generation:u64,
        prior:Option<(u64,u64)>)->Result<(u64,u64)> {
        let prime=independent_prime()?;
        let start=Instant::now();
        let mut demo=DemoHandle::launch(host.to_path_buf(),policy,generation,prior)?;
        let ready=loop{
            if let Some(r)=demo.try_ready(){break r.map_err(|e|anyhow!(e))?}
            if start.elapsed()>Duration::from_secs(12){bail!("mac native preflight timeout")}
            thread::sleep(Duration::from_millis(10));
        };
        let expected=ready.session;
        let result=Arc::new(Mutex::new(None));
        let shared=result.clone();
        let artifact=CString::new(report_dir.join(format!("{name}.ppm")).as_os_str().as_bytes())?;
        demo.authorize_ready(Box::new(move |_|Box::new(Sink{result:shared,artifact,context:ptr::null_mut(),prime})))?;
        let transport=loop{
            if let Some(r)=demo.result(){
                match r {
                    Ok(report)=>break report,
                    Err(error)=>{
                        if let Some(native)=result.lock().unwrap().take(){
                            let json=serde_json::to_string_pretty(&native)?;
                            std::fs::write(report_dir.join(format!("{name}-native-failure.json")),&json)?;
                            eprintln!("{name}: native failure counters: {json}");
                        }
                        return Err(anyhow!(error))
                    }
                }
            }
            if start.elapsed()>Duration::from_secs(u64::from(policy.seconds)+25){bail!("mac native result timeout")}
            thread::sleep(Duration::from_millis(20));
        };
        demo.stop();
        let native=result.lock().unwrap().take().ok_or_else(||anyhow!("native callbacks didn't end"))?;
        let report=Report{transport,native,output:"VideoToolbox + CoreGraphics offscreen + GenericOutput manually paced, no device"};
        let json=serde_json::to_string_pretty(&report)?;
        std::fs::write(report_dir.join(format!("{name}.json")),&json)?;
        println!("{name}: {json}");
        let d=&report.transport;
        let n=&report.native;
        ensure!(n.failures==0 && n.audio_overflows==0 && n.video_overflows==0,"native failure/queue overflow");
        ensure!(n.accepted_frames==expected.total_audio_frames && n.rendered_frames==n.accepted_frames &&
            n.callback_frames==n.rendered_frames && n.render_calls>0 && n.underrun_events==0 && n.underrun_frames==0,
            "native PCM count or underrun invariant: {n:?}");
        ensure!(n.accepted_audio_hash==n.rendered_audio_hash,"actual GenericOutput PCM differs from admitted bytes");
        ensure!(n.peak_audio_frames<=u64::from(policy.sample_rate/2)&&n.peak_video_queue<=24&&n.peak_decoded_queue<=8,"queue limit");
        ensure!(n.decoder_prime_us>0&&n.decoder_sessions==1,"prime or compatible VideoToolbox session reuse failed");
        ensure!(n.accepted_video==expected.total_video_frames&&n.drawn_video==n.accepted_video&&n.decoded_video==n.drawn_video&&
            n.pixel_hash!=0&&n.changed_frames>=expected.total_video_frames/2,"actual VideoToolbox decode/draw invariant");
        ensure!(n.max_av_skew_us<=100000,"headless audio-frame-clock / video render skew >100 ms");
        ensure!(d.dispatch.queue_dropped_audio==0&&d.dispatch.queue_dropped_video==0&&d.dispatch.sink_rejected_audio==0&&d.dispatch.sink_rejected_video==0,
            "transport dispatcher queue drops/rejections");
        ensure!(d.closed_handle_rejected&&d.child_exit_success,"closed handle or child exit");
        if prior.is_some(){ensure!(d.stale_epoch_rejected,"stale epoch accepted")}
        if policy.impair {
            ensure!(d.quality.quality_blocks[2]>0,"missing actual Opus repair");
            ensure!(d.status_history.iter().any(|a|a[0]==2) && d.status_history.iter().any(|a|a[0]==3) &&
                d.status_history.last().is_some_and(|a|a[0]==1),"Hybrid PCM/Opus/probe recovery incomplete");
        } else {ensure!(d.exact_digest_match,"clean host PCM digest mismatch")}
        Ok((expected.generation,expected.epoch))
    }
    pub fn main()->Result<()>{
        let mut args=std::env::args_os().skip(1);
        let host=PathBuf::from(args.next().ok_or_else(||anyhow!("usage: tailremote-mac-native-lab HOST_BINARY REPORT_DIRECTORY"))?);
        let dst=PathBuf::from(args.next().ok_or_else(||anyhow!("missing report directory"))?);
        ensure!(args.next().is_none(),"unexpected arguments");
        std::fs::create_dir_all(&dst)?;
        let first=run(&host,&dst,"clean-48k",OwnerPolicy{sample_rate:48000,hybrid:false,seconds:3,impair:false},1,None)?;
        run(&host,&dst,"hybrid-44k1",OwnerPolicy{sample_rate:44100,hybrid:true,seconds:6,impair:true},2,Some(first))?;
        Ok(())
    }
}
#[cfg(target_os="macos")]
fn main()->anyhow::Result<()>{mac::main()}
#[cfg(not(target_os="macos"))]
fn main(){eprintln!("This device-free lab requires macOS.");std::process::exit(2)}
