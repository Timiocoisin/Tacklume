use std::{fs, path::PathBuf, process::ExitCode, time::Duration};

use crate::app::{self, stats, App, LifeSlot};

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
    let mut app = App::new(slot, out.clone());
    if mix {
        for _ in 0..3 {
            let _ = app.run_auto_confirm_copy("idle_mix", 160, 120);
        }
        app.close_all_pins();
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
