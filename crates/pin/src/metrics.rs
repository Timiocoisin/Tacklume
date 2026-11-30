use crate::timing::{qpc, qpc_freq, qpc_ms};

#[derive(Clone, Debug, Default)]
pub struct StageTimings {
    pub enum_ms: f64,
    pub device_ms: f64,
    pub dup_ms: f64,
    pub acquire_ms: f64,
    pub crop_ms: f64,
    pub pin_create_ms: f64,
    pub pin_present_ms: f64,
    pub capture_release_ms: f64,
    pub t1_t6_ms: f64,
    pub pin_cmd_to_visible_proxy_ms: f64,
    pub notes: String,
}

impl StageTimings {
    pub fn csv_header() -> &'static str {
        "scenario,attempt,status,enum_ms,device_ms,dup_ms,acquire_ms,crop_ms,pin_create_ms,pin_present_ms,capture_release_ms,t1_t6_ms,pin_visible_proxy_ms,notes"
    }

    pub fn csv_line(&self, scenario: &str, attempt: usize, ok: bool) -> String {
        format!(
            "{},{},{},{:.4},{:.4},{:.4},{:.4},{:.4},{:.4},{:.4},{:.4},{:.4},{:.4},{:?}",
            scenario,
            attempt,
            if ok { "ok" } else { "fail" },
            self.enum_ms,
            self.device_ms,
            self.dup_ms,
            self.acquire_ms,
            self.crop_ms,
            self.pin_create_ms,
            self.pin_present_ms,
            self.capture_release_ms,
            self.t1_t6_ms,
            self.pin_cmd_to_visible_proxy_ms,
            self.notes
        )
    }
}

#[derive(Default)]
pub struct Clock {
    pub t0: i64,
}

impl Clock {
    pub fn start() -> Self {
        Self { t0: qpc() }
    }
    pub fn ms_since(&self) -> f64 {
        qpc_ms(self.t0, qpc(), qpc_freq())
    }
}
