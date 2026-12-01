// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Confinement for the out-of-process helper (server design section 10).
//!
//! Linux without root: `prctl(PR_SET_NO_NEW_PRIVS)`, Landlock (raw system calls 444-446, the same
//! numbers on every architecture), closing inherited descriptors, and no core dump of the helper.
//! Landlock needs kernel 5.13; where it is missing `confine` refuses, so the helper never runs
//! unconfined.

extern "C" {
    fn syscall(num: i64, ...) -> i64;
    fn prctl(option: i32, ...) -> i32;
    fn close(fd: i32) -> i32;
}

const SYS_LANDLOCK_CREATE_RULESET: i64 = 444;
const SYS_LANDLOCK_ADD_RULE: i64 = 445;
const SYS_LANDLOCK_RESTRICT_SELF: i64 = 446;
const SYS_CLOSE_RANGE: i64 = 436;
const PR_SET_DUMPABLE: i32 = 4;
const PR_SET_NO_NEW_PRIVS: i32 = 38;
const LANDLOCK_CREATE_RULESET_VERSION: u64 = 1;
const LANDLOCK_RULE_PATH_BENEATH: i64 = 1;

const LL_EXECUTE: u64 = 1 << 0;
const LL_WRITE_FILE: u64 = 1 << 1;
const LL_READ_FILE: u64 = 1 << 2;
const LL_READ_DIR: u64 = 1 << 3;
const LL_REMOVE_DIR: u64 = 1 << 4;
const LL_REMOVE_FILE: u64 = 1 << 5;
const LL_MAKE_CHAR: u64 = 1 << 6;
const LL_MAKE_DIR: u64 = 1 << 7;
const LL_MAKE_REG: u64 = 1 << 8;
const LL_MAKE_SOCK: u64 = 1 << 9;
const LL_MAKE_FIFO: u64 = 1 << 10;
const LL_MAKE_BLOCK: u64 = 1 << 11;
const LL_MAKE_SYM: u64 = 1 << 12;
const LL_REFER: u64 = 1 << 13;
const LL_TRUNCATE: u64 = 1 << 14;
const LL_IOCTL_DEV: u64 = 1 << 15;

#[repr(C)]
struct RulesetAttr {
    handled_access_fs: u64,
}

#[repr(C, packed)]
struct PathBeneath {
    allowed_access: u64,
    parent_fd: i32,
}

/// The Landlock ABI version of this kernel, or None when Landlock is not available.
pub fn landlock_abi() -> Option<u32> {
    // SAFETY: with a null attribute, size 0 and the VERSION flag the call only returns the ABI
    // version number; it reads and writes no memory.
    let v = unsafe { syscall(SYS_LANDLOCK_CREATE_RULESET, 0usize, 0usize, LANDLOCK_CREATE_RULESET_VERSION) };
    if v >= 1 {
        Some(v as u32)
    } else {
        None
    }
}

/// Every descriptor above standard error is closed (what the server held open is not the helper's).
pub fn close_inherited_fds() {
    // SAFETY: `close_range` takes two descriptor numbers and flags; it touches no memory.
    let r = unsafe { syscall(SYS_CLOSE_RANGE, 3u32, u32::MAX, 0u32) };
    if r != 0 {
        for fd in 3..4096 {
            // SAFETY: closing a descriptor number; one that is not open just returns an error.
            unsafe {
                close(fd);
            }
        }
    }
}

/// The process leaves no core dump and cannot be inspected by another process of the same user
/// through `ptrace` or `/proc/<pid>/mem`.
pub fn set_undumpable() {
    // SAFETY: `prctl` with PR_SET_DUMPABLE takes integers and touches no memory.
    unsafe {
        prctl(PR_SET_DUMPABLE, 0u64, 0u64, 0u64, 0u64);
    }
}

/// Confines this process, for the rest of its life: no new privileges, and the file system
/// reachable only through `paths` (each `(path, write)`: read-only, or read and write). Everything
/// else, the data directory included, answers "permission denied". Errors say why; the caller must
/// not run unconfined.
pub fn confine(paths: &[(std::path::PathBuf, bool)]) -> Result<(), String> {
    use std::os::unix::io::AsRawFd;
    let abi = landlock_abi().ok_or_else(|| "this kernel has no Landlock (needs Linux 5.13 or later), so the helper cannot be confined".to_string())?;
    let mut handled = LL_EXECUTE
        | LL_WRITE_FILE
        | LL_READ_FILE
        | LL_READ_DIR
        | LL_REMOVE_DIR
        | LL_REMOVE_FILE
        | LL_MAKE_CHAR
        | LL_MAKE_DIR
        | LL_MAKE_REG
        | LL_MAKE_SOCK
        | LL_MAKE_FIFO
        | LL_MAKE_BLOCK
        | LL_MAKE_SYM;
    if abi >= 2 {
        handled |= LL_REFER;
    }
    if abi >= 3 {
        handled |= LL_TRUNCATE;
    }
    if abi >= 5 {
        handled |= LL_IOCTL_DEV;
    }
    // SAFETY: no new privileges is a one-way switch taking integers only.
    if unsafe { prctl(PR_SET_NO_NEW_PRIVS, 1u64, 0u64, 0u64, 0u64) } != 0 {
        return Err("cannot set no-new-privileges".into());
    }
    let attr = RulesetAttr { handled_access_fs: handled };
    // SAFETY: `attr` is a live `#[repr(C)]` struct of the size passed.
    let fd = unsafe { syscall(SYS_LANDLOCK_CREATE_RULESET, &attr as *const RulesetAttr, std::mem::size_of::<RulesetAttr>(), 0u64) };
    if fd < 0 {
        return Err(format!("landlock_create_ruleset failed ({})", std::io::Error::last_os_error()));
    }
    let fd = fd as i32;
    let mut result = Ok(());
    for (path, write) in paths {
        let Ok(f) = std::fs::File::open(path) else { continue }; // not there: nothing is allowed under it
        let Ok(md) = f.metadata() else { continue };
        let mut allowed = LL_READ_FILE | LL_READ_DIR;
        if *write {
            allowed |= LL_WRITE_FILE | LL_REMOVE_DIR | LL_REMOVE_FILE | LL_MAKE_DIR | LL_MAKE_REG | LL_TRUNCATE;
        }
        if md.is_file() {
            allowed &= LL_READ_FILE | LL_WRITE_FILE | LL_TRUNCATE;
        }
        allowed &= handled;
        let rule = PathBeneath { allowed_access: allowed, parent_fd: f.as_raw_fd() };
        // SAFETY: `rule` is a live packed struct of the layout the kernel documents; `fd` is the
        // ruleset made above and `f` stays open for the call.
        let r = unsafe { syscall(SYS_LANDLOCK_ADD_RULE, fd as i64, LANDLOCK_RULE_PATH_BENEATH, &rule as *const PathBeneath, 0u64) };
        if r != 0 {
            result = Err(format!("landlock_add_rule for {} failed ({})", path.display(), std::io::Error::last_os_error()));
            break;
        }
    }
    if result.is_ok() {
        // SAFETY: restricts this thread group with the ruleset `fd`; integers only.
        if unsafe { syscall(SYS_LANDLOCK_RESTRICT_SELF, fd as i64, 0u64) } != 0 {
            result = Err(format!("landlock_restrict_self failed ({})", std::io::Error::last_os_error()));
        }
    }
    // SAFETY: closing the ruleset descriptor made above.
    unsafe {
        close(fd);
    }
    result
}
