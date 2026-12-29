// TailRemote Native Studio Shell — Entry Point
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).

mod app;
mod paint;
mod viewer_ffi;
mod win32_sys;

use app::{run_studio_shell, ShellConfig};
use std::env;
use std::process;

fn print_help() {
    println!("TailRemote Native Studio Shell (Windows x64, AGPL-3.0)");
    println!("Embeds tailremote_native_viewer.dll into a real central child HWND (external_hwnd).");
    println!("No Electron, no WebView, no network sockets, no mic/camera/screen capture.\n");
    println!("Usage: tailremote-studio-shell.exe [options]");
    println!("  --width <W>                  Initial window client width (default: 1280)");
    println!("  --height <H>                 Initial window client height (default: 800)");
    println!("  --ci-smoke                   Automated external-HWND smoke (WARP + null audio, non-physical)");
    println!("  --duration-sec <N>           Duration for --ci-smoke (default: 2.0)");
    println!("  --force-warp                 Force D3D11 WARP software adapter");
    println!("  --null-audio                 Use null paced CI audio sink instead of WASAPI");
    println!("  --json-report <path>         Write telemetry + CPU/RAM JSON report");
    println!("  --capture-home <path.bmp>    Capture Home screen screenshot in --ci-smoke");
    println!("  --capture-session <path.bmp> Capture live Session screen screenshot in --ci-smoke");
    println!("  -h, --help                   Show this help");
}

fn main() {
    let mut cfg = ShellConfig::default();
    let args: Vec<String> = env::args().collect();
    let mut i = 1usize;

    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                print_help();
                return;
            }
            "--ci-smoke" => {
                cfg.ci_smoke = true;
                cfg.force_warp = true;
                cfg.use_null_audio_ci = true;
                cfg.allow_missing_mf = true;
            }
            "--force-warp" => cfg.force_warp = true,
            "--null-audio" => cfg.use_null_audio_ci = true,
            "--width" if i + 1 < args.len() => {
                i += 1;
                if let Ok(v) = args[i].parse::<i32>() {
                    cfg.width = v.clamp(760, 3840);
                }
            }
            "--height" if i + 1 < args.len() => {
                i += 1;
                if let Ok(v) = args[i].parse::<i32>() {
                    cfg.height = v.clamp(500, 2160);
                }
            }
            "--duration-sec" if i + 1 < args.len() => {
                i += 1;
                if let Ok(v) = args[i].parse::<f64>() {
                    cfg.duration_sec = v.clamp(0.8, 30.0);
                }
            }
            "--json-report" if i + 1 < args.len() => {
                i += 1;
                cfg.json_report_path = Some(args[i].clone());
            }
            "--capture-home" if i + 1 < args.len() => {
                i += 1;
                cfg.capture_home_bmp = Some(args[i].clone());
            }
            "--capture-session" if i + 1 < args.len() => {
                i += 1;
                cfg.capture_session_bmp = Some(args[i].clone());
            }
            other => {
                eprintln!("Unknown argument: {other}");
                print_help();
                process::exit(2);
            }
        }
        i += 1;
    }

    if let Err(err) = run_studio_shell(cfg) {
        eprintln!("Studio Shell error: {err}");
        process::exit(1);
    }
}
