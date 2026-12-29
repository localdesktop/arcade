//! Kernel compatibility: syscalls the guest libc tries that the device kernel or the tracer cannot handle get the answer that makes libc fall back (e.g. `clone3` returns `ENOSYS` so glibc uses `clone`, which ptrace follows).
//!
//! The answers in [`ERRNO`] come straight from the seccomp filter, without a stop; [`enter`]
//! gives the same answers when the tracer runs without seccomp. Also keeps the guest from making
//! itself undumpable, which would lock the tracer out of its memory.

use std::os::unix::fs::FileExt;

use crate::arch::nr;
use crate::ctx::Ctx;
use crate::errno::{Errno, Result};
use crate::fast;
use crate::mem;
use crate::syscall::Syscall;
use crate::tracee::Tracee;

pub const TRAPPED: &[i64] = if cfg!(target_os = "android") {
    &[nr::MEMFD_CREATE, nr::SECCOMP]
} else {
    &[nr::SECCOMP]
};

/// Syscalls that fail with a fixed errno, answered by the seccomp filter itself.
pub const ERRNO: &[(i64, Errno)] = &[(nr::CLONE3, Errno::ENOSYS)];

/// `prctl` options the seccomp filter traps (the rest of `prctl` runs untraced).
pub const TRAPPED_PRCTL_OPTIONS: &[u32] =
    &[libc::PR_SET_DUMPABLE as u32, libc::PR_SET_SECCOMP as u32];

/// `memfd_create` names whose callers fall back to something Android allows: Qt's JIT
/// (executable memfd mappings), PHP's opcache lock (`F_SETLKW` on a memfd) and apk-tools'
/// `execveat` of a memfd. Entries are `(name, is_prefix)`.
const MEMFD_REFUSED: &[(&[u8], bool)] = &[
    (b"JITCode:", true),
    (b"opcache_lock", false),
    (b"lib/apk/exec/", true),
];

/// The flags Wine maps files with, unlike the linker of glibc, which adds `MAP_DENYWRITE`.
pub const WINE_MAP: u32 = (libc::MAP_FIXED | libc::MAP_PRIVATE) as u32;

/// Whether this maps a part of a Windows program to run it. All of the file at once is only
/// read, unless its sections aren't aligned to pages: then Wine runs it from there.
fn runs_windows_program(t: &Tracee, args: &[u64; 6]) -> bool {
    let read = || {
        let file = std::fs::File::open(format!("/proc/{}/fd/{}", t.pid, args[4] as i32))?;
        let mut start = [0; 4096];
        let length = file.read_at(&mut start, 0)?;
        std::io::Result::Ok((file, start, length))
    };
    let Ok((file, start, length)) = read() else {
        return false;
    };
    if length < 64 || !start.starts_with(b"MZ") {
        return false;
    }
    let number = |at: usize| Some(u32::from_le_bytes(start.get(at..at + 4)?.try_into().ok()?));
    let alignment = number(60)
        .and_then(|it| number(it as usize + 56))
        .unwrap_or(1);
    let is_whole = args[5] == 0 && file.metadata().is_ok_and(|it| args[1] >= it.len());
    !(is_whole && alignment % 4096 == 0)
}

pub fn enter(ctx: &mut Ctx, t: &mut Tracee, sc: &mut Syscall) -> Result<()> {
    let _ = ctx;
    if let Some(&(_, e)) = ERRNO.iter().find(|&&(n, _)| n == sc.nr) {
        return Err(e);
    }
    match sc.nr {
        // Android doesn't let an app run code of a file that it changed in memory, which is what
        // Wine does with the DLLs that it moves. When it can't map one, it reads it instead.
        nr::MMAP
            if cfg!(target_os = "android")
                && sc.args[3] as u32 == WINE_MAP
                && sc.args[2] & libc::PROT_WRITE as u64 != 0
                && runs_windows_program(t, &sc.args) =>
        {
            return Err(Errno::EACCES)
        }
        nr::PRCTL if sc.args[0] == libc::PR_SET_DUMPABLE as u64 => sc.skip(0),
        // Strict mode, or a filter. With a flag, or without the filter's address, it is a question.
        nr::SECCOMP if sc.args[..3] == [0, 0, 0] || sc.args[0] == 1 && sc.args[2] != 0 => {
            fast::turn_off(t)
        }
        nr::PRCTL if sc.args[0] == libc::PR_SET_SECCOMP as u64 && sc.args[1..3] != [2, 0] => {
            fast::turn_off(t)
        }
        nr::MEMFD_CREATE if TRAPPED.contains(&nr::MEMFD_CREATE) => {
            if let Ok(name) = mem::read_cstr(t.pid, sc.args[0], 249) {
                if MEMFD_REFUSED.iter().any(|&(p, prefix)| {
                    if prefix {
                        name.starts_with(p)
                    } else {
                        name == p
                    }
                }) {
                    return Err(Errno::EACCES);
                }
            }
        }
        _ => {}
    }
    Ok(())
}
