use std::time::Duration;

pub const READY_TIMEOUT: Duration = Duration::from_secs(10);
pub const STABILITY_WINDOW: Duration = Duration::from_secs(15);

pub fn ready_timeout() -> Duration {
    std::env::var("AGENT_DOCTOR_LAUNCHER_READY_TIMEOUT_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map(Duration::from_millis)
        .unwrap_or(READY_TIMEOUT)
}

pub fn stability_window() -> Duration {
    std::env::var("AGENT_DOCTOR_LAUNCHER_STABILITY_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map(Duration::from_millis)
        .unwrap_or(STABILITY_WINDOW)
}
