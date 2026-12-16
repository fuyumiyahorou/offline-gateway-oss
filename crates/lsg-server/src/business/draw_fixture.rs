//! Test-only loopback harness. The production executable has no tape or clock override.
use super::*;
pub(super) static RUN: std::sync::OnceLock<(i64, bool)> = std::sync::OnceLock::new();
pub(super) fn ticket(bound: u64) -> Result<u64> {
    let Some(&(_, first)) = RUN.get() else {
        return economy_rules::random_below(bound);
    };
    let roll = if first {
        0
    } else {
        bound.checked_sub(1).context("zero weight")?
    };
    eprintln!("ticket {bound} {roll}");
    Ok(roll)
}
