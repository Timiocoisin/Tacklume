use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

pub fn qpc() -> i64 {
    let mut v = 0i64;
    unsafe {
        let _ = QueryPerformanceCounter(&mut v);
    }
    v
}

pub fn qpc_freq() -> i64 {
    let mut v = 0i64;
    unsafe {
        let _ = QueryPerformanceFrequency(&mut v);
    }
    v
}

pub fn qpc_ms(start: i64, end: i64, freq: i64) -> f64 {
    if freq <= 0 {
        0.0
    } else {
        (end - start) as f64 * 1000.0 / freq as f64
    }
}
