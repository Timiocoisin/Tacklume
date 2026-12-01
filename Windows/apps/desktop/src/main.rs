//! Tacklume desktop application.

#![cfg_attr(feature = "desktop-release", windows_subsystem = "windows")]

mod app;
mod config;
mod diagnostics;
mod editor;
mod encode_worker;
mod platform;

use std::{env, fs, path::PathBuf, process::ExitCode};

use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

use crate::app::LifeSlot;
use crate::diagnostics::{commands, render_fixture};
use crate::editor::session as annotate_ui;
use crate::platform::runtime::run_interactive;

fn enable_dpi() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

fn parse_kv(args: &[String]) -> std::collections::HashMap<String, String> {
    let mut m = std::collections::HashMap::new();
    let mut i = 0;
    while i < args.len() {
        if args[i].starts_with("--") {
            let k = args[i][2..].to_string();
            if i + 1 < args.len() && !args[i + 1].starts_with("--") {
                m.insert(k, args[i + 1].clone());
                i += 2;
            } else {
                m.insert(k, "1".into());
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    m
}

fn default_out(interactive: bool) -> PathBuf {
    let data = env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir)
        .join("Tacklume");
    if interactive {
        return data;
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    data.join("diagnostics")
        .join(format!("run-{stamp}-{}", std::process::id()))
}

fn main() -> ExitCode {
    enable_dpi();
    let raw: Vec<String> = env::args().skip(1).collect();
    let map = parse_kv(&raw);
    let mode = map
        .get("mode")
        .cloned()
        .or_else(|| raw.first().cloned())
        .unwrap_or_else(|| "interactive".into());
    // If first arg is a known mode without --mode
    let mode = if matches!(
        mode.as_str(),
        "interactive"
            | "auto-bench"
            | "auto-copy"
            | "idle-first"
            | "idle-hold"
            | "stress"
            | "pixel-check"
            | "render-fixture"
            | "help"
    ) {
        mode
    } else {
        map.get("mode")
            .cloned()
            .unwrap_or_else(|| "interactive".into())
    };

    if mode == "help" || map.contains_key("help") {
        eprintln!(
            "Tacklume --mode interactive|auto-bench|auto-copy|idle-first|idle-hold|stress|pixel-check|render-fixture \\\n  --lifecycle S0|S1|S2|S3|S4 --out DIR --n N --hold-ms MS --primary-only (auto-bench)"
        );
        return ExitCode::SUCCESS;
    }

    let out = map
        .get("out")
        .map(PathBuf::from)
        .unwrap_or_else(|| default_out(mode == "interactive"));
    if let Err(error) = fs::create_dir_all(&out) {
        let message = format!("无法创建数据目录 {}：{error}", out.display());
        if mode == "interactive" {
            annotate_ui::message_tip("Tacklume", &message);
        } else {
            eprintln!("{message}");
        }
        return ExitCode::FAILURE;
    }
    if map.contains_key("input-trace") {
        annotate_ui::enable_trace();
        tacklume_capture::overlay::set_editor_diagnostics(
            map.contains_key("gpu-probe"),
            map.contains_key("evidence-capture"),
        );
    }
    let slot = map
        .get("lifecycle")
        .and_then(|s| LifeSlot::parse(s))
        .unwrap_or(LifeSlot::S1);

    match mode.as_str() {
        "auto-bench" => return commands::run_auto_bench(&out, slot, &map),
        "auto-copy" => return commands::run_auto_copy(&out, slot, &map),
        "idle-first" => return commands::run_idle_first(&out, slot, &map),
        "idle-hold" => return commands::run_idle_hold(&out, slot, &map),
        "stress" => return commands::run_stress(&out, slot, &map),
        "pixel-check" => return commands::run_pixel_check(&out, slot),
        "render-fixture" => {
            return match render_fixture::write_fixture(&out, &map) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("fixture: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        _ => {}
    }

    run_interactive(out, slot)
}
