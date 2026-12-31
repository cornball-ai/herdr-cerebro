// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! All privileged setup happens before the first byte of media arrives.
//! The only handles retained are the control socket, PCM pipe, stderr and
//! a fresh, anonymous input file. No desktop, network or Matrix handles.
use libc::*;
use std::{
    fs::{self, File},
    io::{self, Error},
    os::{fd::FromRawFd, unix::net::UnixStream},
};

fn checked(result: c_long) -> io::Result<c_long> {
    if result < 0 {
        Err(Error::last_os_error())
    } else {
        Ok(result)
    }
}

pub fn prepare() -> io::Result<()> {
    // SAFETY: scalar-only Linux process controls, in the new worker before
    // opening any application files. No Rust handles above fd 2 exist yet.
    unsafe {
        checked(syscall(SYS_close_range, 3u32, u32::MAX, 0u32))?;
        checked(prctl(PR_SET_PDEATHSIG, SIGKILL, 0, 0, 0).into())?;
        checked(prctl(PR_SET_DUMPABLE, 0, 0, 0, 0).into())?;
        checked(prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0).into())?;
        for (resource, limit) in [
            (RLIMIT_AS, 3 * 1024 * 1024 * 1024),
            (RLIMIT_CORE, 0),
            (RLIMIT_NOFILE, 64),
            (RLIMIT_FSIZE, cerebro_media::LIMIT),
        ] {
            let limits = rlimit {
                rlim_cur: limit,
                rlim_max: limit,
            };
            checked(setrlimit(resource, &limits).into())?;
        }
    }
    Ok(())
}

pub fn confine() -> io::Result<(UnixStream, File)> {
    if fs::read_dir("/proc/self/task")?.count() != 1 {
        return Err(Error::other("unexpected thread before confinement"));
    }
    // SAFETY: libc owns no additional descriptors used by the application.
    // The parent provided fd 0 exclusively as our connected control socket.
    // Each new descriptor is checked and transferred once to an owning type.
    let (channel, file) = unsafe {
        checked(syscall(SYS_close_range, 3u32, u32::MAX, 0u32))?;
        let fd = checked(memfd_create(c"media".as_ptr(), MFD_CLOEXEC | MFD_ALLOW_SEALING).into())?;
        (UnixStream::from_raw_fd(0), File::from_raw_fd(fd as i32))
    };

    // Landlock ABI 3 adds TRUNCATE. Allow only the null device used by
    // ALSA's null sink. Never grant access to a directory or audio server.
    #[repr(C, packed)]
    struct PathRule {
        access: u64,
        fd: i32,
    }
    let rights = (1u64 << 15) - 1;
    // SAFETY: the aligned u64 is the complete v3 filesystem ruleset, and
    // restrict_self borrows the returned fd only for the duration of the call.
    unsafe {
        let rules = checked(syscall(
            SYS_landlock_create_ruleset,
            &rights,
            size_of::<u64>(),
            0u32,
        ))?;
        let null = checked(open(c"/dev/null".as_ptr(), O_PATH | O_CLOEXEC).into())?;
        let rule = PathRule {
            access: (1 << 1) | (1 << 2),
            fd: null as i32,
        };
        checked(syscall(SYS_landlock_add_rule, rules, 1u32, &rule, 0u32))?;
        close(null as i32);
        let result = checked(syscall(SYS_landlock_restrict_self, rules, 0u32));
        close(rules as i32);
        result?;
    }
    filter()?;
    Ok((channel, file))
}

pub fn seal(fd: i32) -> io::Result<()> {
    // SAFETY: fd is our live input file. Seals only reduce its permissions.
    let seals = F_SEAL_SEAL | F_SEAL_SHRINK | F_SEAL_GROW | F_SEAL_WRITE;
    checked(unsafe { fcntl(fd, F_ADD_SEALS, seals) }.into())?;
    Ok(())
}

fn ins(code: u16, jt: u8, jf: u8, k: u32) -> sock_filter {
    sock_filter { code, jt, jf, k }
}

#[cfg(target_arch = "x86_64")]
fn policy() -> Vec<sock_filter> {
    // Classic BPF over struct seccomp_data. Require native x86_64, then
    // compare the full syscall number (including any x32 bit).
    const LOAD: u16 = 0x20;
    const EQ: u16 = 0x15;
    const RET: u16 = 0x06;
    const ALLOW: u32 = SECCOMP_RET_ALLOW;
    const DENY: u32 = SECCOMP_RET_ERRNO | EPERM as u32;
    let mut code = vec![
        ins(LOAD, 0, 0, 4),
        ins(EQ, 1, 0, 0xc000003e),
        ins(RET, 0, 0, SECCOMP_RET_KILL_PROCESS),
        ins(LOAD, 0, 0, 0),
    ];
    for nr in [
        SYS_read,
        SYS_write,
        SYS_readv,
        SYS_writev,
        SYS_pread64,
        SYS_lseek,
        SYS_recvfrom,
        SYS_sendto,
        SYS_close,
        SYS_fstat,
        SYS_newfstatat,
        SYS_fcntl,
        SYS_dup,
        SYS_dup2,
        SYS_dup3,
        SYS_pipe,
        SYS_pipe2,
        SYS_eventfd2,
        SYS_poll,
        SYS_ppoll,
        SYS_select,
        SYS_pselect6,
        SYS_epoll_ctl,
        SYS_epoll_create1,
        SYS_epoll_wait,
        SYS_epoll_pwait,
        SYS_mmap,
        SYS_munmap,
        SYS_mremap,
        SYS_mprotect,
        SYS_madvise,
        SYS_brk,
        SYS_futex,
        SYS_set_robust_list,
        SYS_rseq,
        SYS_sigaltstack,
        SYS_rt_sigaction,
        SYS_rt_sigprocmask,
        SYS_rt_sigreturn,
        SYS_rt_sigtimedwait,
        SYS_clock_gettime,
        SYS_clock_nanosleep,
        SYS_nanosleep,
        SYS_gettimeofday,
        SYS_sched_yield,
        SYS_sched_getaffinity,
        SYS_getrandom,
        SYS_getpid,
        SYS_gettid,
        SYS_getuid,
        SYS_geteuid,
        SYS_getgid,
        SYS_getegid,
        SYS_exit,
        SYS_exit_group,
        SYS_restart_syscall,
    ] {
        code.push(ins(EQ, 0, 1, nr as u32));
        code.push(ins(RET, 0, 0, ALLOW));
    }
    // glibc falls back to clone when clone3 is unavailable. Accept only
    // the flags used by pthread_create, never a new process or namespace.
    let pthread = CLONE_VM
        | CLONE_FS
        | CLONE_FILES
        | CLONE_SIGHAND
        | CLONE_THREAD
        | CLONE_SYSVSEM
        | CLONE_SETTLS
        | CLONE_PARENT_SETTID
        | CLONE_CHILD_CLEARTID;
    code.extend([
        ins(EQ, 0, 1, SYS_clone3 as u32),
        ins(RET, 0, 0, SECCOMP_RET_ERRNO | ENOSYS as u32),
        ins(EQ, 0, 4, SYS_clone as u32),
        ins(LOAD, 0, 0, 16),
        ins(EQ, 0, 1, pthread as u32),
        ins(RET, 0, 0, ALLOW),
        // The accumulator now holds flags. Never interpret them as a syscall.
        ins(RET, 0, 0, DENY),
        // Only /dev/null is allowed by Landlock. Disallow O_PATH,
        // O_CREAT and truncation even for paths outside ordinary mounts.
        ins(EQ, 0, 4, SYS_openat as u32),
        ins(LOAD, 0, 0, 32),
        ins(0x54, 0, 0, (O_PATH | O_CREAT | O_TRUNC) as u32),
        ins(EQ, 0, 1, 0),
        ins(RET, 0, 0, ALLOW),
        ins(RET, 0, 0, DENY),
    ]);
    code
}

#[cfg(target_arch = "x86_64")]
fn filter() -> io::Result<()> {
    let mut code = policy();
    let prog = sock_fprog {
        len: code.len() as u16,
        filter: code.as_mut_ptr(),
    };
    // SAFETY: the kernel copies the complete live BPF array synchronously.
    let result = unsafe {
        syscall(
            SYS_seccomp,
            SECCOMP_SET_MODE_FILTER,
            SECCOMP_FILTER_FLAG_TSYNC,
            &prog,
        )
    };
    if checked(result)? != 0 {
        return Err(Error::other("seccomp thread mismatch"));
    }
    Ok(())
}

#[cfg(not(target_arch = "x86_64"))]
fn filter() -> io::Result<()> {
    Err(Error::other("no media sandbox for this architecture"))
}

pub fn limit_audio_pipe() -> io::Result<()> {
    // SAFETY: resize our inherited pipe to about 21ms of PCM. This also
    // rejects interactive use with a terminal instead of a pipe.
    checked(unsafe { fcntl(1, F_SETPIPE_SZ, 4096) }.into())?;
    Ok(())
}

#[cfg(all(test, target_arch = "x86_64"))]
mod tests {
    use super::*;

    // Evaluate the exact filter in memory. A regression must never spawn
    // a process or install seccomp on the test runner.
    fn verdict(nr: c_long, first: u32, third: u32) -> u32 {
        let code = policy();
        let mut pc = 0;
        let mut acc = 0;
        loop {
            let op = code[pc];
            pc += 1;
            match op.code {
                0x20 => {
                    acc = match op.k {
                        0 => nr as u32,
                        4 => 0xc000003e,
                        16 => first,
                        32 => third,
                        _ => unreachable!(),
                    }
                }
                0x54 => acc &= op.k,
                0x15 => pc += usize::from(if acc == op.k { op.jt } else { op.jf }),
                0x06 => return op.k,
                _ => unreachable!(),
            }
        }
    }

    #[test]
    fn argument_checks_always_return_before_next_syscall() {
        let denied = SECCOMP_RET_ERRNO | EPERM as u32;
        for nr in [SYS_clone, SYS_socket, SYS_execve, SYS_fork, SYS_ptrace] {
            for flags in [0, SYS_openat as u32, CLONE_VM as u32, u32::MAX] {
                assert_eq!(verdict(nr, flags, 0), denied);
            }
        }
        assert_eq!(verdict(SYS_openat, 0, O_CREAT as u32), denied);
        assert_eq!(verdict(SYS_openat, 0, O_WRONLY as u32), SECCOMP_RET_ALLOW);
        assert_eq!(verdict(SYS_read, 0, 0), SECCOMP_RET_ALLOW);
    }
}
