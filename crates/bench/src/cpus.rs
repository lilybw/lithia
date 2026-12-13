// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Limiting a run to some of the machine's logical CPUs: the whole process's affinity on Linux and
//! Windows, which threads started later inherit; elsewhere only the runtime's worker count.

/// The logical CPUs a run uses and how they were enforced.
pub struct Limit {
    pub cpus: Vec<usize>,
    pub how: &'static str,
}

/// Restricts the process to the first `n` CPUs it may use; call before any thread starts.
pub fn limit(n: usize) -> Limit {
    let allowed: Vec<usize> = allowed();
    let cpus: Vec<usize> = allowed.into_iter().take(n.max(1)).collect();
    let how: &'static str = if pin(&cpus) { "process affinity" } else { "runtime workers only" };
    Limit { cpus, how }
}

/// The CPUs the process may run on now.
pub fn allowed() -> Vec<usize> {
    platform::allowed()
        .unwrap_or_else(|| (0..std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get)).collect())
}

fn pin(cpus: &[usize]) -> bool {
    platform::pin(cpus)
}

#[cfg(target_os = "linux")]
mod platform {
    pub fn allowed() -> Option<Vec<usize>> {
        // SAFETY: a zeroed `cpu_set_t` is a valid empty set, and the call writes at most its size.
        let set: libc::cpu_set_t = unsafe {
            let mut set: libc::cpu_set_t = std::mem::zeroed();
            if libc::sched_getaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &mut set) != 0 {
                return None;
            }
            set
        };
        // SAFETY: `CPU_ISSET` only reads the set, for indices below its size.
        Some((0..libc::CPU_SETSIZE as usize).filter(|cpu: &usize| unsafe { libc::CPU_ISSET(*cpu, &set) }).collect())
    }

    pub fn pin(cpus: &[usize]) -> bool {
        // SAFETY: as above; affinity set on the calling thread before others start is inherited by them.
        unsafe {
            let mut set: libc::cpu_set_t = std::mem::zeroed();
            for cpu in cpus {
                libc::CPU_SET(*cpu, &mut set);
            }
            libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &set) == 0
        }
    }
}

#[cfg(windows)]
mod platform {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessAffinityMask, SetProcessAffinityMask};

    pub fn allowed() -> Option<Vec<usize>> {
        let mut process: usize = 0;
        let mut system: usize = 0;
        // SAFETY: both pointers are to live locals; the pseudo-handle of the current process needs no closing.
        if unsafe { GetProcessAffinityMask(GetCurrentProcess(), &mut process, &mut system) } == 0 {
            return None;
        }
        Some((0..usize::BITS as usize).filter(|bit: &usize| process & (1 << bit) != 0).collect())
    }

    pub fn pin(cpus: &[usize]) -> bool {
        let mask: usize = cpus.iter().fold(0, |mask: usize, cpu: &usize| mask | (1 << cpu));
        // SAFETY: as above.
        mask != 0 && unsafe { SetProcessAffinityMask(GetCurrentProcess(), mask) } != 0
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod platform {
    pub fn allowed() -> Option<Vec<usize>> {
        None
    }

    pub fn pin(_: &[usize]) -> bool {
        false
    }
}
