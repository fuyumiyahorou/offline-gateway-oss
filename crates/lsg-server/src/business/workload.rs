//! Independent evidence streams share decoded masters. Never split a transaction.

#[cfg(windows)]
fn free_mib() -> usize {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut memory = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: the length matches the live, writable structure passed to Windows.
    if unsafe { GlobalMemoryStatusEx(&mut memory) } == 0 {
        return 6400;
    }
    (memory.ullAvailPhys >> 20) as usize
}
#[cfg(not(windows))]
fn free_mib() -> usize {
    usize::MAX
}
pub(super) fn workers(tasks: usize) -> usize {
    workers_with_default(tasks, 16)
}
pub(super) fn workers_with_default(tasks: usize, default: usize) -> usize {
    let hardware = std::thread::available_parallelism().map_or(1, usize::from);
    let requested = std::env::var("LSG_WORKERS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(hardware.min(default));
    let budget = free_mib().saturating_sub(6400) / 256;
    requested.clamp(1, hardware).min(tasks).min(budget.max(1))
}

pub(super) const MASTER: &str = "b21bcca549ccfbdf4b7e751df2ebcd82d5ae533d5768979c0b0f6bad78fe77a2";
#[derive(Clone, Copy, Default)]
pub(super) struct ReleaseRules {
    pub historical: bool,
    pub personal: bool,
}
pub(super) fn rules(boosted: bool, pin: &str) -> ReleaseRules {
    ReleaseRules {
        historical: enabled(boosted, pin),
        personal: boosted
            && pin == MASTER
            && std::env::var("LSG_PERSONAL_BOSS").as_deref() == Ok("1"),
    }
}
pub(super) fn enabled(boosted: bool, pin: &str) -> bool {
    boosted && !pin.is_empty() && !crate::byo::windows().is_empty()
}
// Source timestamps from historical-window, personal repeat evidence and
// scenario-prerequisites historical-open-window cases, sorted by phase key.
pub(super) fn window(enabled: bool, key: (i64, i64)) -> Option<i64> {
    if !enabled {
        return None;
    }
    let rows = crate::byo::windows();
    rows.binary_search_by_key(&key, |r| (r[0], r[1]))
        .ok()
        .map(|i| rows[i][2])
}
pub(super) fn verification_clock() -> anyhow::Result<i64> {
    Ok(std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs() as i64)
}
#[test]
fn scoped_windows() {
    assert!(!enabled(false, MASTER));
    assert!(!enabled(true, "different"));
    assert_eq!(window(false, (94064901, 1)), None);
    assert_eq!(window(true, (94064901, 1)), None);
    assert_eq!(window(true, (94064901, 999)), None);
    assert_eq!(window(true, (94071191, 1)), None);
}

pub(super) fn pair<A: Send, B>(
    one: impl FnOnce() -> anyhow::Result<A> + Send,
    two: impl FnOnce() -> anyhow::Result<B>,
) -> anyhow::Result<(A, B)> {
    if workers(2) == 1 {
        return Ok((one()?, two()?));
    }
    std::thread::scope(|s| {
        let job = s.spawn(one);
        let second = two();
        let first = job
            .join()
            .map_err(|_| anyhow::anyhow!("startup worker panicked"))??;
        Ok((first, second?))
    })
}
