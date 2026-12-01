//! Application orchestration: tray → hotkey → overlay → annotate → pin/output.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use tacklume_capture::capture::DxgiCapture;
use tacklume_capture::coordinate::DesktopGeom;
use tacklume_capture::lifecycle::{LifecycleController, LifecyclePolicy};
use tacklume_capture::metrics::InteractionTimings;
use tacklume_capture::overlay::{set_host_ptr, OverlayHost};
use tacklume_capture::readback::readback_selection;
use tacklume_capture::selection::SelectionModel;
use tacklume_capture::snapshot::overlay_requires_fresh_frame;
use tacklume_output::clipboard::copy_image;
use tacklume_output::image::{OwnedImage, SourceType};
use tacklume_output::output::default_clipboard_combo;
use tacklume_pin::pin::{PinImage, PinManager};
use tacklume_pin::render::BackendKind;

use crate::editor::session::{self as annotate_ui, AnnotateOutcome};
use crate::encode_worker::{BoundedEncodeWorker, EncodeJob};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifeSlot {
    S0,
    S1,
    S2,
    S3,
    S4,
}

impl LifeSlot {
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_uppercase().as_str() {
            "S0" | "C0" => Some(Self::S0),
            "S1" | "C1" => Some(Self::S1),
            "S2" => Some(Self::S2),
            "S3" => Some(Self::S3),
            "S4" => Some(Self::S4),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::S0 => "S0_C0_full_release",
            Self::S1 => "S1_C1_device_resident",
            Self::S2 => "S2_defer_5s",
            Self::S3 => "S3_defer_15s",
            Self::S4 => "S4_defer_30s",
        }
    }

    pub fn to_policy(self) -> LifecyclePolicy {
        match self {
            Self::S0 => LifecyclePolicy::OnDemand,
            Self::S1 => LifecyclePolicy::Resident,
            Self::S2 => LifecyclePolicy::Deferred { retain_secs: 5 },
            Self::S3 => LifecyclePolicy::Deferred { retain_secs: 15 },
            Self::S4 => LifecyclePolicy::Deferred { retain_secs: 30 },
        }
    }
}

pub struct App {
    pub capture: DxgiCapture,
    pub life: LifecycleController,
    pub slot: LifeSlot,
    pub pins: PinManager,
    pub geom: DesktopGeom,
    pub out_dir: PathBuf,
    pub save_dir: PathBuf,
    pub busy: bool,
    pub benchmark_primary_only: bool,
    pub encoder: BoundedEncodeWorker,
    pub last_timings: Option<InteractionTimings>,
    pub metrics_csv: PathBuf,
    pub attempt: usize,
    /// Last `GetLastInputInfo` timestamp seen, for activity-driven prewarm.
    last_input_time: u32,
}

impl App {
    pub fn new(slot: LifeSlot, out_dir: PathBuf) -> Self {
        let save_dir = out_dir.join("saves");
        fs::create_dir_all(&save_dir).ok();
        let metrics_csv = out_dir.join("interaction_timings.csv");
        if !metrics_csv.exists() {
            let _ = fs::write(
                &metrics_csv,
                "attempt,scenario,ok,t1_t3_ms,t3_t6_ms,t1_t6_ms,t8_ready_ms,notes\n",
            );
        }
        Self {
            capture: DxgiCapture::default(),
            life: LifecycleController::new(slot.to_policy()),
            slot,
            pins: PinManager::new(BackendKind::Gdi),
            geom: DesktopGeom::refresh(),
            out_dir,
            save_dir,
            busy: false,
            benchmark_primary_only: false,
            encoder: BoundedEncodeWorker::spawn(),
            last_timings: None,
            metrics_csv,
            attempt: 0,
            last_input_time: last_input_time(),
        }
        .prewarmed()
    }

    /// Pay device creation once at startup instead of inside the first hotkey.
    fn prewarmed(mut self) -> Self {
        self.capture.prewarm();
        tacklume_capture::overlay::prewarm();
        self
    }

    pub fn tick_lifecycle(&mut self) {
        if self.life.tick_expire() {
            self.capture.drop_devices();
        }
        self.prewarm_on_activity();
    }

    /// After a long idle the device was released for memory; rebuild it as soon
    /// as the user is active again, i.e. before the capture hotkey arrives.
    pub fn prewarm_on_activity(&mut self) {
        if self.capture.is_warm() {
            return;
        }
        let now = last_input_time();
        if now == self.last_input_time {
            return;
        }
        self.last_input_time = now;
        self.capture.prewarm();
        tacklume_capture::overlay::prewarm();
        wake_compositor();
    }

    /// Force the warm path (benchmarks and tests only).
    pub fn force_prewarm(&mut self) {
        self.capture.prewarm();
        tacklume_capture::overlay::prewarm();
        wake_compositor();
        self.last_input_time = last_input_time();
    }

    pub fn create_pin(&mut self, mut pin: PinImage) -> Result<(), String> {
        let config = crate::config::AppConfig::load();
        pin.always_on_top = config.pin_default_topmost;
        pin.opacity = config.pin_default_opacity;
        pin.wheel_scale_step = config.pin_scale_step;
        self.pins.create_interactive(pin).map(|_| ())
    }

    pub fn close_all_pins(&mut self) {
        self.pins.close_all();
    }

    /// Interactive capture: freeze → overlay → select → annotate.
    pub fn run_interactive_capture(
        &mut self,
        owner: windows::Win32::Foundation::HWND,
        scenario: &str,
        hotkey_qpc: Option<i64>,
        start_long: bool,
    ) -> Result<(), String> {
        if self.busy {
            return Err("busy".into());
        }
        self.busy = true;
        let r = self.capture_session(scenario, hotkey_qpc, false, Some(owner), start_long);
        self.busy = false;
        r.map(|_| ())
    }

    /// Automated: synthetic selection on primary, optional annotate skip → copy.
    pub fn run_auto_confirm_copy(
        &mut self,
        scenario: &str,
        sel_w: i32,
        sel_h: i32,
    ) -> Result<InteractionTimings, String> {
        if self.busy {
            return Err("busy".into());
        }
        self.busy = true;
        let r = self.capture_session_auto(scenario, sel_w, sel_h, true);
        self.busy = false;
        r
    }

    pub fn run_auto_visible_only(&mut self, scenario: &str) -> Result<InteractionTimings, String> {
        if self.busy {
            return Err("busy".into());
        }
        self.busy = true;
        let r = self.capture_session(scenario, None, true, None, false);
        self.busy = false;
        r
    }

    fn capture_session(
        &mut self,
        scenario: &str,
        hotkey_qpc: Option<i64>,
        auto_cancel_after_present: bool,
        owner: Option<windows::Win32::Foundation::HWND>,
        start_long: bool,
    ) -> Result<InteractionTimings, String> {
        assert!(overlay_requires_fresh_frame());
        let mut t = InteractionTimings::default();
        t.mark_t1_now();
        if let Some(hotkey_qpc) = hotkey_qpc {
            t.t1_hotkey_qpc = Some(hotkey_qpc);
        }
        t.mark_t2_now();
        let outcome = (|| {
            let mut frozen = if auto_cancel_after_present && self.benchmark_primary_only {
                self.capture.freeze_primary_fresh()?
            } else {
                self.capture.freeze_all_fresh()?
            };
            t.mark_t3_now();
            self.geom = DesktopGeom::refresh();
            let mut host = OverlayHost::create_with_editor(&frozen, self.geom.bounds, true)?;
            t.mark_t4_now();
            host.present_all()?;
            t.mark_t5_now();
            t.mark_t6_now();
            t.notes = format!(
                "life={};t7=NOT_TESTED;outputs={}",
                self.slot.label(),
                frozen.len()
            );
            for item in &host.uploads {
                t.notes.push_str(&format!(
                    ";output={} readback_bytes={} map_ms={:.3} upload_ms={:.3} {}",
                    item.output,
                    item.bytes,
                    item.map_sync_ms,
                    item.upload_ms,
                    item.pixel_parameters
                ));
            }
            if auto_cancel_after_present {
                std::thread::sleep(Duration::from_millis(40));
                return Ok(());
            }
            let (outcome, metrics) = annotate_ui::run_annotate_session(
                &mut host,
                &mut frozen,
                &self.save_dir,
                start_long,
                || self.capture.freeze_all_fresh(),
            )?;
            drop(host);
            drop(frozen);
            if let Some(ms) = metrics.release_to_toolbar_ms {
                t.notes.push_str(&format!(";release_to_toolbar_ms={ms:.3}"));
            }
            if !metrics.preview_ms.is_empty() {
                let (_, mean, _, p95, _, max) = stats(&metrics.preview_ms);
                t.notes.push_str(&format!(";preview_n={} preview_mean_ms={mean:.3} preview_p95_ms={p95:.3} preview_max_ms={max:.3}", metrics.preview_ms.len()));
            }
            match outcome {
                AnnotateOutcome::Cancelled => t.notes.push_str(";annotate=cancel"),
                AnnotateOutcome::Copied(anchor) => {
                    t.notes.push_str(";annotate=copy");
                    if let Some(owner) = owner {
                        unsafe {
                            crate::platform::runtime::show_copy_at(owner, anchor);
                        }
                    }
                }

                AnnotateOutcome::TextCopied(anchor) => {
                    t.notes.push_str(";annotate=ocr_copy");
                    if let Some(owner) = owner {
                        unsafe {
                            crate::platform::runtime::show_copy_notice_at(
                                owner,
                                anchor,
                                "已复制文字",
                            );
                        }
                    }
                }
                AnnotateOutcome::Saved(p) => {
                    t.notes.push_str(&format!(";annotate=save:{}", p.display()));
                    if crate::config::AppConfig::load().save_notice {
                        annotate_ui::message_tip("已保存图像", &p.display().to_string());
                    }
                }
                AnnotateOutcome::Pinned { x, y, image } => {
                    self.create_pin(PinImage::from_bgra(
                        image.width,
                        image.height,
                        image.pixel_buffer,
                        x,
                        y,
                    ))?;
                    t.notes.push_str(";annotate=pin");
                }
            }
            Ok::<(), String>(())
        })();

        self.end_session_resources();
        if let Err(e) = &outcome {
            t.notes.push_str(&format!(";error={e}"));
        }
        self.log_timings(scenario, outcome.is_ok(), &t);
        self.last_timings = Some(t.clone());
        self.attempt += 1;
        outcome.map(|_| t)
    }

    fn capture_session_auto(
        &mut self,
        scenario: &str,
        sel_w: i32,
        sel_h: i32,
        do_copy: bool,
    ) -> Result<InteractionTimings, String> {
        let mut t = InteractionTimings::default();
        t.mark_t1_now();
        t.mark_t2_now();
        let frozen = self.capture.freeze_all_fresh()?;
        t.mark_t3_now();
        self.geom = DesktopGeom::refresh();
        let mut host = OverlayHost::create(&frozen, self.geom.bounds)?;
        set_host_ptr(&mut *host as *mut _ as usize);
        t.mark_t4_now();
        let primary = self
            .geom
            .monitors
            .iter()
            .find(|m| m.is_primary)
            .unwrap_or(&self.geom.monitors[0]);
        let mut sel = SelectionModel::default();
        let x0 = primary.rect.left + 80;
        let y0 = primary.rect.top + 80;
        sel.rect = Some(tacklume_capture::coordinate::NormRect {
            left: x0,
            top: y0,
            right: x0 + sel_w,
            bottom: y0 + sel_h,
        });
        *host.selection.lock().unwrap() = sel;
        let _ = host.present_all()?;
        t.mark_t5_now();
        t.mark_t6_now();
        let r = host.selection.lock().unwrap().rect;
        {
            let mut d = host.done.lock().unwrap();
            d.selection = r;
            d.confirmed = true;
        }
        let result = host.take_result();
        set_host_ptr(0);
        host.destroy();
        let rect = result.selection.ok_or("no selection")?;
        let (img, _) = readback_selection(&frozen, rect)?;
        drop(frozen);
        self.after_readback(img, rect.left, rect.top, &mut t, do_copy)?;
        self.end_session_resources();
        t.notes
            .push_str(&format!(";life={};t7=NOT_TESTED", self.slot.label()));
        self.log_timings(scenario, true, &t);
        self.last_timings = Some(t.clone());
        self.attempt += 1;
        Ok(t)
    }

    fn after_readback(
        &mut self,
        img: tacklume_capture::readback::BgraImage,
        _screen_x: i32,
        _screen_y: i32,
        t: &mut InteractionTimings,
        auto_copy: bool,
    ) -> Result<(), String> {
        let owned =
            OwnedImage::from_bgra(img.width, img.height, img.pixels, SourceType::CaptureCrop)?;
        if auto_copy {
            let _ = copy_image(&owned, default_clipboard_combo())?;
            t.notes.push_str(";auto_copy=1");
            return Ok(());
        }
        Err("synthetic readback is only used for auto-copy".into())
    }

    fn end_session_resources(&mut self) {
        // Free the per-capture textures before deciding whether the device
        // stays warm; otherwise a resident device keeps hundreds of MiB of
        // staging memory alive between captures.
        self.capture.flush();
        self.life.on_session_end();
        if !self.life.should_keep_device_after_session() {
            self.capture.drop_devices();
        }
    }

    fn log_timings(&self, scenario: &str, ok: bool, t: &InteractionTimings) {
        let s = t.spans_ms();
        let line = format!(
            "{},{},{},{:.4},{:.4},{:.4},{:.4},\"{}\"",
            self.attempt + 1,
            scenario,
            if ok { "ok" } else { "fail" },
            s.t1_t3.unwrap_or(-1.0),
            s.t3_t5.unwrap_or(-1.0) + s.t5_t6.unwrap_or(0.0),
            s.t1_t6.unwrap_or(-1.0),
            -1.0, // t8 embedded in notes
            t.notes.replace('"', "'")
        );
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.metrics_csv)
            .ok();
        if let Some(ref mut f) = f {
            let _ = writeln!(f, "{line}");
        }
    }

    pub fn enqueue_png(&self, img: &OwnedImage, path: PathBuf) -> Result<(), String> {
        self.encoder.try_enqueue(EncodeJob::Png {
            image: img.clone(),
            path,
        })
    }
}

pub fn append_line(path: &Path, line: &str) {
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{line}");
    }
}

fn last_input_time() -> u32 {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    if unsafe { GetLastInputInfo(&mut info) }.as_bool() {
        info.dwTime
    } else {
        0
    }
}

/// The first DWM flush after a long idle can take ~100 ms while the compositor
/// leaves its low-power state; do it during prewarm, not inside the capture.
fn wake_compositor() {
    unsafe {
        let _ = windows::Win32::Graphics::Dwm::DwmFlush();
    }
}

pub fn stats(vals: &[f64]) -> (usize, f64, f64, f64, f64, f64) {
    if vals.is_empty() {
        return (0, 0.0, 0.0, 0.0, 0.0, 0.0);
    }
    let mut v = vals.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = v.len();
    let mean = v.iter().sum::<f64>() / n as f64;
    let median = if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    };
    let p95 = v[((0.95 * n as f64).ceil() as usize).max(1) - 1];
    (n, mean, median, p95, v[0], v[n - 1])
}

pub fn sample_ready(path: &Path, pid: u32, tag: &str) {
    let _ = fs::write(
        path,
        format!("pid={pid} tag={tag} t={:?}\n", Instant::now()),
    );
}
