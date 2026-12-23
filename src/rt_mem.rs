//! Real-time memory locking and high-resolution monotonic clock helpers.
//!
//! Locking audio ring buffers in physical RAM reduces the probability of page
//! faults when the system is under heavy memory pressure.

/// Guard that unlocks a previously `VirtualLock`-ed memory range on drop.
#[derive(Debug)]
pub struct RamLockGuard {
    #[cfg(windows)]
    ptr: *const core::ffi::c_void,
    #[cfg(windows)]
    len: usize,
    locked: bool,
}

// SAFETY: The guard only keeps the process-wide VirtualLock pin active until Drop
// and never dereferences the pointer.
unsafe impl Send for RamLockGuard {}
unsafe impl Sync for RamLockGuard {}

impl RamLockGuard {
    /// Returns `true` if the backing pages were pinned in physical RAM.
    #[must_use]
    pub fn is_locked(&self) -> bool {
        self.locked
    }

    /// Returns an unlocked no-op guard.
    #[must_use]
    pub fn unlocked() -> Self {
        Self {
            #[cfg(windows)]
            ptr: core::ptr::null(),
            #[cfg(windows)]
            len: 0,
            locked: false,
        }
    }
}

#[cfg(windows)]
impl Drop for RamLockGuard {
    fn drop(&mut self) {
        if self.locked && !self.ptr.is_null() && self.len > 0 {
            // SAFETY: `ptr` and `len` match a successful `VirtualLock` call.
            unsafe {
                let _ = windows::Win32::System::Memory::VirtualUnlock(self.ptr, self.len);
            }
        }
    }
}

/// Attempts to pin the slice's pages in physical RAM.
///
/// Fails gracefully (returning a guard with `is_locked() == false`) when the
/// operating system denies the lock due to working-set quota limits.
#[must_use]
pub fn lock_slice_in_ram<T>(slice: &[T]) -> RamLockGuard {
    let byte_len = core::mem::size_of_val(slice);
    if byte_len == 0 {
        return RamLockGuard::unlocked();
    }

    #[cfg(windows)]
    {
        let ptr = slice.as_ptr().cast::<core::ffi::c_void>();
        // SAFETY: `slice` stays alive for the duration the owner holds this guard
        // (buffers are never reallocated after `lock_slice_in_ram`).
        let ok = unsafe { windows::Win32::System::Memory::VirtualLock(ptr, byte_len) }.is_ok();
        RamLockGuard {
            ptr: if ok { ptr } else { core::ptr::null() },
            len: if ok { byte_len } else { 0 },
            locked: ok,
        }
    }

    #[cfg(not(windows))]
    {
        let _ = byte_len;
        RamLockGuard::unlocked()
    }
}

/// Returns a monotonic timestamp in seconds backed by `QueryPerformanceCounter`
/// on Windows (or `std::time::Instant` on non-Windows hosts).
#[must_use]
pub fn qpc_seconds() -> f64 {
    #[cfg(windows)]
    {
        use std::sync::OnceLock;
        use windows::Win32::System::Performance::{
            QueryPerformanceCounter, QueryPerformanceFrequency,
        };

        static FREQ: OnceLock<f64> = OnceLock::new();
        let freq = *FREQ.get_or_init(|| {
            let mut value: i64 = 0;
            // SAFETY: valid out-pointer.
            if unsafe { QueryPerformanceFrequency(&mut value) }.is_ok() && value > 0 {
                value as f64
            } else {
                1.0
            }
        });

        let mut counter: i64 = 0;
        // SAFETY: valid out-pointer.
        if unsafe { QueryPerformanceCounter(&mut counter) }.is_ok() {
            counter as f64 / freq
        } else {
            0.0
        }
    }

    #[cfg(not(windows))]
    {
        use std::sync::OnceLock;
        use std::time::Instant;
        static START: OnceLock<Instant> = OnceLock::new();
        START.get_or_init(Instant::now).elapsed().as_secs_f64()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_slice_returns_unlocked_guard() {
        let empty: [f32; 0] = [];
        let guard = lock_slice_in_ram(&empty);
        assert!(!guard.is_locked());
    }

    #[test]
    fn qpc_seconds_is_monotonic() {
        let t1 = qpc_seconds();
        let t2 = qpc_seconds();
        assert!(t2 >= t1);
    }
}
