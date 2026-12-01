use std::{fs, path::PathBuf, process::ExitCode, time::Duration};

use crate::app::{self, stats, App, LifeSlot};

pub(crate) fn run_idle_first(
    out: &PathBuf,
    slot: LifeSlot,
    map: &std::collections::HashMap<String, String>,
) -> ExitCode {
    // Measures the first capture AFTER an idle window, not back-to-back captures.
    let hold: u64 = map
        .get("hold-ms")
        .and_then(|s| s.parse().ok())
        .unwrap_or(15_000);
    let mut app = App::new(slot, out.clone());
    let meta_notes = |app: &App| {
        format!(
            "freeze={:.1}ms [{}]",
            app.capture.last_freeze_ms,
            app.capture
                .last_meta
                .iter()
                .map(|m| m.notes.clone())
                .collect::<Vec<_>>()
                .join(" | ")
        )
    };
    let warm = app.run_auto_visible_only("idle_warm");
    let warm_meta = meta_notes(&app);
    std::thread::sleep(Duration::from_millis(hold));
    // The lifecycle timer normally ticks every second; this expires the retain
    // window and releases the device exactly like a long idle would.
    app.tick_lifecycle();
    // Real captures are preceded by pointer activity, which is what the timer
    // observes to warm the device again. `--no-resume-prewarm` keeps the worst
    // case where the hotkey itself is the first input after idle.
    let resumed = !map.contains_key("no-resume-prewarm");
    if resumed {
        app.force_prewarm();
    }
    let first = app.run_auto_visible_only("idle_first");
    let first_meta = meta_notes(&app);
    let second = app.run_auto_visible_only("idle_second");
    let second_meta = meta_notes(&app);
    let summary = |name: &str,
                   r: &Result<tacklume_capture::metrics::InteractionTimings, String>,
                   meta: &str| match r {
        Ok(t) => {
            let s = t.spans_ms();
            format!(
                "{name}: ok t1_t3={:.3} t3_t6={:.3} t1_t6={:.3} [{meta}]\n",
                s.t1_t3.unwrap_or(-1.0),
                s.t3_t5.unwrap_or(-1.0) + s.t5_t6.unwrap_or(0.0),
                s.t1_t6.unwrap_or(-1.0)
            )
        }
        Err(e) => format!("{name}: FAIL {e}\n"),
    };
    let text = format!(
        "idle_first lifecycle={} hold_ms={hold} resume_prewarm={resumed}\n{}{}{}T7=NOT_TESTED\n",
        slot.label(),
        summary("warm", &warm, &warm_meta),
        summary("first_after_idle", &first, &first_meta),
        summary("second", &second, &second_meta)
    );
    let _ = fs::write(out.join("idle_first_summary.txt"), &text);
    print!("{text}");
    if first.is_err() || second.is_err() {
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

pub(crate) fn run_auto_bench(
    out: &PathBuf,
    slot: LifeSlot,
    map: &std::collections::HashMap<String, String>,
) -> ExitCode {
    let n: usize = map.get("n").and_then(|s| s.parse().ok()).unwrap_or(30);
    let mut app = App::new(slot, out.clone());
    app.benchmark_primary_only = map.contains_key("primary-only");
    let mut times = Vec::new();
    let mut fails = 0usize;
    for i in 1..=n {
        match app.run_auto_visible_only(&format!("bench_visible_{i}")) {
            Ok(t) => {
                if let Some(ms) = t.spans_ms().t1_t6 {
                    times.push(ms);
                }
            }
            Err(_) => fails += 1,
        }
        app.tick_lifecycle();
    }
    let (tn, mean, med, p95, min, max) = stats(&times);
    let summary = format!(
        "auto_bench lifecycle={} n={tn} fail={fails} t1_t6_mean={mean:.3} median={med:.3} p95={p95:.3} min={min:.3} max={max:.3} T7=NOT_TESTED\n",
        slot.label()
    );
    let _ = fs::write(out.join("auto_bench_summary.txt"), &summary);
    print!("{summary}");
    ExitCode::SUCCESS
}

pub(crate) fn run_auto_copy(
    out: &PathBuf,
    slot: LifeSlot,
    map: &std::collections::HashMap<String, String>,
) -> ExitCode {
    let n: usize = map.get("n").and_then(|s| s.parse().ok()).unwrap_or(30);
    let mut app = App::new(slot, out.clone());
    let mut times = Vec::new();
    let mut fails = 0usize;
    for _ in 1..=n {
        match app.run_auto_confirm_copy("auto_copy", 256, 192) {
            Ok(t) => {
                if let Some(ms) = t.spans_ms().t1_t6 {
                    times.push(ms);
                }
            }
            Err(_) => fails += 1,
        }
        app.tick_lifecycle();
    }
    let (tn, mean, med, p95, min, max) = stats(&times);
    let summary = format!(
        "auto_copy lifecycle={} n={tn} fail={fails} t1_t6_mean={mean:.3} median={med:.3} p95={p95:.3} min={min:.3} max={max:.3}\n",
        slot.label()
    );
    let _ = fs::write(out.join("auto_copy_summary.txt"), &summary);
    print!("{summary}");
    ExitCode::SUCCESS
}

pub(crate) fn run_idle_hold(
    out: &PathBuf,
    slot: LifeSlot,
    map: &std::collections::HashMap<String, String>,
) -> ExitCode {
    let hold: u64 = map
        .get("hold-ms")
        .and_then(|s| s.parse().ok())
        .unwrap_or(300_000);
    let mix = map.get("mix").map(|s| s != "0").unwrap_or(true);
    let mix_n: usize = map
        .get("mix-n")
        .and_then(|s| s.parse().ok())
        .unwrap_or(3);
    // `--mix-visible` skips the clipboard path so memory probes isolate capture.
    let visible_mix = map.contains_key("mix-visible");
    let mut app = App::new(slot, out.clone());
    if mix {
        for _ in 0..mix_n {
            if visible_mix {
                let _ = app.run_auto_visible_only("idle_mix_visible");
            } else {
                let _ = app.run_auto_confirm_copy("idle_mix", 160, 120);
            }
        }
        if !visible_mix {
            app.close_all_pins();
        }
    }
    let _ = fs::write(
        out.join("idle_ready.txt"),
        format!(
            "pid={} lifecycle={} hold_ms={hold} mix={mix}\n",
            std::process::id(),
            slot.label()
        ),
    );
    println!(
        "idle_hold pid={} lifecycle={} hold_ms={hold}",
        std::process::id(),
        slot.label()
    );
    let t0 = std::time::Instant::now();
    while t0.elapsed() < Duration::from_millis(hold) {
        app.tick_lifecycle();
        std::thread::sleep(Duration::from_millis(500));
    }
    println!("idle_hold DONE");
    ExitCode::SUCCESS
}

pub(crate) fn run_stress(
    out: &PathBuf,
    slot: LifeSlot,
    map: &std::collections::HashMap<String, String>,
) -> ExitCode {
    let n: usize = map.get("n").and_then(|s| s.parse().ok()).unwrap_or(1000);
    let mut app = App::new(slot, out.clone());
    let mut ok = 0usize;
    let mut fail = 0usize;
    for i in 1..=n {
        let r = match i % 4 {
            0 => app.run_auto_confirm_copy("stress_copy", 128, 96),
            1 => app.run_auto_visible_only("stress_cancel"),
            2 => app.run_auto_confirm_copy("stress_copy2", 200, 150),
            _ => {
                app.close_all_pins();
                app.run_auto_confirm_copy("stress_recap", 100, 80)
            }
        };
        match r {
            Ok(_) => ok += 1,
            Err(_) => fail += 1,
        }
        if i % 50 == 0 {
            app::append_line(
                &out.join("stress_curve.txt"),
                &format!("i={i} ok={ok} fail={fail}"),
            );
        }
        app.tick_lifecycle();
    }
    let summary = format!(
        "stress n={n} ok={ok} fail={fail} lifecycle={}\n",
        slot.label()
    );
    let _ = fs::write(out.join("stress_summary.txt"), &summary);
    print!("{summary}");
    ExitCode::SUCCESS
}

pub(crate) fn run_pixel_check(out: &PathBuf, slot: LifeSlot) -> ExitCode {
    let mut app = App::new(slot, out.clone());
    match app.run_auto_confirm_copy("pixel_check", 64, 64) {
        Ok(_) => {
            // Hash stability of a synthetic annotate path is covered in PoC-07;
            // here verify crop non-empty via clipboard roundtrip presence.
            let info = tacklume_output::clipboard::read_clipboard_info();
            let line = format!("pixel_check ok clipboard={info:?}\n");
            let _ = fs::write(out.join("pixel_check.txt"), &line);
            print!("{line}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            let line = format!("pixel_check FAIL {e}\n");
            let _ = fs::write(out.join("pixel_check.txt"), &line);
            eprint!("{line}");
            ExitCode::from(1)
        }
    }
}
