// TailRemote Native Studio Shell v2 — Entry Point
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).

mod app;
mod icon_renderer;
mod paint;
mod viewer_ffi;
mod win32_sys;

use app::{run_studio_shell, ShellConfig};
use std::env;
use std::process;

fn print_help() {
    println!("TailRemote Native Studio Shell v2 (Windows x64, AGPL-3.0)");
    println!("Embeds tailremote_native_viewer.dll into a central child HWND (external_hwnd).");
    println!("No Electron, no WebView, no network sockets, no mic/camera/screen capture.\n");
    println!("Usage: tailremote-studio-shell.exe [options]");
    println!("  --width <W>                         Initial client width (default: 1280)");
    println!("  --height <H>                        Initial client height (default: 800)");
    println!("  --ci-smoke                          Automated v2 flow + external-HWND smoke (WARP + null)");
    println!("  --duration-sec <N>                  Duration for --ci-smoke (default: 2.0)");
    println!("  --force-warp                        Force D3D11 WARP software adapter");
    println!("  --null-audio                        Use null paced CI audio sink instead of WASAPI");
    println!("  --json-report <path>                Write telemetry + CPU/RAM JSON report");
    println!("  --capture-home <path.bmp>           Capture Home screen screenshot");
    println!("  --capture-preflight <path.bmp>      Capture Preflight screen screenshot");
    println!("  --capture-invite <path.bmp>         Capture Invite window screenshot");
    println!("  --capture-session-collapsed <p.bmp> Capture Session (sidebar collapsed) screenshot");
    println!("  --capture-mixer-expanded <path.bmp> Capture Session (mixer sidebar open) screenshot");
    println!("  --capture-gallery <path.bmp>        Capture gallery with mixer");
    println!("  --capture-input-menu <path.bmp>     Capture icon-only dropdown open");
    println!("  --ci-layout-dpi <100|125|150>        CI-only layout-scale override");
    println!("  --capture-settings <path.bmp>       Capture Settings window screenshot");
    println!("  -h, --help                          Show this help");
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
                    cfg.height = v.clamp(520, 2160);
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
            "--capture-preflight" if i + 1 < args.len() => {
                i += 1;
                cfg.capture_preflight_bmp = Some(args[i].clone());
            }
            "--capture-invite" if i + 1 < args.len() => {
                i += 1;
                cfg.capture_invite_bmp = Some(args[i].clone());
            }
            "--capture-session-collapsed" if i + 1 < args.len() => {
                i += 1;
                cfg.capture_session_collapsed_bmp = Some(args[i].clone());
            }
            "--capture-mixer-expanded" if i + 1 < args.len() => {
                i += 1;
                cfg.capture_mixer_expanded_bmp = Some(args[i].clone());
            }
            "--capture-gallery" if i + 1 < args.len() => {
                i += 1;
                cfg.capture_gallery_bmp=Some(args[i].clone());
            }
            "--capture-input-menu" if i + 1 < args.len() => {
                i += 1;
                cfg.capture_input_menu_bmp=Some(args[i].clone());
            }
            "--ci-layout-dpi" if i+1<args.len() => {
                i+=1;
                cfg.ci_layout_dpi=match args[i].as_str() {
                    "100"=>Some(1.0),"125"=>Some(1.25),"150"=>Some(1.5),
                    _=>{eprintln!("Expected 100,125,150");process::exit(2);}
                };
            }
            "--capture-settings" if i + 1 < args.len() => {
                i += 1;
                cfg.capture_settings_bmp = Some(args[i].clone());
            }
            other => {
                eprintln!("Unknown argument: {other}");
                print_help();
                process::exit(2);
            }
        }
        i += 1;
    }

    if cfg.ci_layout_dpi.is_some() && !cfg.ci_smoke {
        eprintln!("--ci-layout-dpi requires --ci-smoke");
        process::exit(2);
    }
    if let Err(err) = run_studio_shell(cfg) {
        eprintln!("Studio Shell error: {err}");
        process::exit(1);
    }
}
