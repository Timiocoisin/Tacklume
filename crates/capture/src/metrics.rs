//! Interaction timing T0..T7.

use crate::timing::{qpc, qpc_freq, qpc_ms};

#[derive(Clone, Debug, Default)]
pub struct InteractionTimings {
    pub t0_external_qpc: Option<i64>,
    pub t1_hotkey_qpc: Option<i64>,
    pub t2_capture_start_qpc: Option<i64>,
    pub t3_freeze_ready_qpc: Option<i64>,
    pub t4_overlay_ready_qpc: Option<i64>,
    pub t5_d2d_submit_qpc: Option<i64>,
    pub t6_present_return_qpc: Option<i64>,
    pub t7_visible_proxy_qpc: Option<i64>,
    pub notes: String,
}

impl InteractionTimings {
    pub fn mark_t1_now(&mut self) {
        self.t1_hotkey_qpc = Some(qpc());
    }
    pub fn mark_t2_now(&mut self) {
        self.t2_capture_start_qpc = Some(qpc());
    }
    pub fn mark_t3_now(&mut self) {
        self.t3_freeze_ready_qpc = Some(qpc());
    }
    pub fn mark_t4_now(&mut self) {
        self.t4_overlay_ready_qpc = Some(qpc());
    }
    pub fn mark_t5_now(&mut self) {
        self.t5_d2d_submit_qpc = Some(qpc());
    }
    pub fn mark_t6_now(&mut self) {
        self.t6_present_return_qpc = Some(qpc());
    }

    pub fn spans_ms(&self) -> TimingSpans {
        let f = qpc_freq();
        let span = |a: Option<i64>, b: Option<i64>| match (a, b) {
            (Some(s), Some(e)) => Some(qpc_ms(s, e, f)),
            _ => None,
        };
        TimingSpans {
            t0_t1: span(self.t0_external_qpc, self.t1_hotkey_qpc),
            t1_t3: span(self.t1_hotkey_qpc, self.t3_freeze_ready_qpc),
            t3_t5: span(self.t3_freeze_ready_qpc, self.t5_d2d_submit_qpc),
            t5_t6: span(self.t5_d2d_submit_qpc, self.t6_present_return_qpc),
            t1_t6: span(self.t1_hotkey_qpc, self.t6_present_return_qpc),
            t0_t7: span(self.t0_external_qpc, self.t7_visible_proxy_qpc),
            t4_ready: span(self.t1_hotkey_qpc, self.t4_overlay_ready_qpc),
        }
    }

    pub fn csv_line(&self, scenario: &str, attempt: usize, ok: bool) -> String {
        let s = self.spans_ms();
        format!(
            "{},{},{},{:.4},{:.4},{:.4},{:.4},{:.4},{:.4},{:.4},{:?}",
            scenario,
            attempt,
            if ok { "ok" } else { "fail" },
            s.t0_t1.unwrap_or(-1.0),
            s.t1_t3.unwrap_or(-1.0),
            s.t3_t5.unwrap_or(-1.0),
            s.t5_t6.unwrap_or(-1.0),
            s.t1_t6.unwrap_or(-1.0),
            s.t0_t7.unwrap_or(-1.0),
            s.t4_ready.unwrap_or(-1.0),
            self.notes
        )
    }
}

#[derive(Clone, Debug, Default)]
pub struct TimingSpans {
    pub t0_t1: Option<f64>,
    pub t1_t3: Option<f64>,
    pub t3_t5: Option<f64>,
    pub t5_t6: Option<f64>,
    pub t1_t6: Option<f64>,
    pub t0_t7: Option<f64>,
    pub t4_ready: Option<f64>,
}

pub const INTERACTION_CSV_HEADER: &str =
    "scenario,attempt,status,t0_t1_ms,t1_t3_ms,t3_t5_ms,t5_t6_ms,t1_t6_ms,t0_t7_ms,t1_t4_ms,notes";
