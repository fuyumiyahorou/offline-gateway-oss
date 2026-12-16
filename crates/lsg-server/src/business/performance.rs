//! Opt-in local stage timings. Never records payloads, identities or credentials.
pub(super) struct Trace {
    label: &'static str,
    started: Option<std::time::Instant>,
}
impl Trace {
    pub(super) fn new(label: &'static str, enabled: bool) -> Self {
        Self {
            label,
            started: (enabled && std::env::var_os("LSG_PROFILE_BATTLE").is_some())
                .then(std::time::Instant::now),
        }
    }
    pub(super) fn mark(&self, stage: &'static str) {
        if let Some(started) = self.started {
            eprintln!(
                "{}",
                serde_json::json!({"profile":self.label,"stage":stage,"seconds":started.elapsed().as_secs_f64()})
            );
        }
    }
}
