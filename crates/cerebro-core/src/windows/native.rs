// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Only this module calls Win32. Inspect security descriptors without
//! rewriting any permissions on the user's files or profile.
use std::{
    ffi::OsStr,
    fs::File,
    io,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{HANDLE_FLAG_INHERIT, LocalFree, SetHandleInformation},
    Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER,
        Authorization::{GetSecurityInfo, SE_FILE_OBJECT},
        DACL_SECURITY_INFORMATION, EqualSid, GetAce, GetTokenInformation, IsValidAcl,
        IsWellKnownSid, OWNER_SECURITY_INFORMATION, TOKEN_QUERY, TOKEN_USER, TokenUser,
        WinBuiltinAdministratorsSid, WinLocalSystemSid,
    },
    System::{
        Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize},
        SystemServices::{ACCESS_ALLOWED_ACE_TYPE, ACCESS_DENIED_ACE_TYPE},
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
    UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
};

pub(super) fn private(file: &File) -> bool {
    let mut token = null_mut();
    let mut storage = [0usize; 32];
    let mut size = 0;
    let (mut owner, mut acl, mut descriptor) = (null_mut(), null_mut(), null_mut());
    // SAFETY: Windows supplies the token handle on success. The aligned
    // buffer holds TOKEN_USER and its SID until the last comparison below.
    // GetTokenInformation fails if it cannot fit the result.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let token = OwnedHandle::from_raw_handle(token);
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            storage.as_mut_ptr().cast(),
            size_of_val(&storage) as u32,
            &mut size,
        ) == 0
        {
            return false;
        }
        let user = (*storage.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        // GetSecurityInfo returns owner and ACL pointers into descriptor.
        // Free it once, after the last borrowed ACE is inspected.
        if GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut acl,
            null_mut(),
            &mut descriptor,
        ) != 0
        {
            return false;
        }
        // Elevated processes can create files owned by Administrators.
        // Trust the same three principals for ownership and access.
        let trusted = |sid| {
            EqualSid(user, sid) != 0
                || IsWellKnownSid(sid, WinLocalSystemSid) != 0
                || IsWellKnownSid(sid, WinBuiltinAdministratorsSid) != 0
        };
        let ok = !owner.is_null()
            && trusted(owner)
            && !acl.is_null()
            && IsValidAcl(acl) != 0
            && (*acl).AceCount > 0
            && (0..u32::from((*acl).AceCount)).all(|i| {
                let mut ace = null_mut();
                if GetAce(acl, i, &mut ace) == 0 {
                    return false;
                }
                // Reject unfamiliar grant types, including conditional ones.
                // Check inheritable grants too. Children hold private data.
                match u32::from((*ace.cast::<ACE_HEADER>()).AceType) {
                    ACCESS_DENIED_ACE_TYPE => true,
                    ACCESS_ALLOWED_ACE_TYPE => {
                        let sid = (&raw mut (*ace.cast::<ACCESS_ALLOWED_ACE>()).SidStart).cast();
                        trusted(sid)
                    }
                    _ => false,
                }
            });
        LocalFree(descriptor);
        ok
    }
}

/// Keep the caller's pipes out of a long-running child. Redirecting the
/// child's stdio to NUL doesn't clear inheritance on the original handles.
pub fn isolate_worker_pipes() -> io::Result<()> {
    fn isolate(stream: impl AsRawHandle + winapi_util::AsHandleRef) -> io::Result<()> {
        if winapi_util::file::typ(&stream).is_ok_and(|kind| kind.is_pipe()) {
            // SAFETY: stream owns a borrow of the live standard handle.
            // Change only its inheritance flag, without closing the handle.
            if unsafe { SetHandleInformation(stream.as_raw_handle(), HANDLE_FLAG_INHERIT, 0) } == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }
    isolate(io::stdin())?;
    isolate(io::stdout())?;
    isolate(io::stderr())
}

#[test]
fn worker_does_not_inherit_reply_pipes() -> io::Result<()> {
    use std::{env, process::Command};
    use windows_sys::Win32::Foundation::GetHandleInformation;
    // Only change flags inside the isolated process with piped output.
    if env::var_os("CEREBRO_TEST_INHERITANCE").is_none() {
        let result = Command::new(env::current_exe()?)
            .env("CEREBRO_TEST_INHERITANCE", "1")
            .args([
                "--exact",
                "windows::native::worker_does_not_inherit_reply_pipes",
                "--nocapture",
            ])
            .output()?;
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(String::from_utf8_lossy(&result.stdout).contains("reply pipes checked"));
        return Ok(());
    }
    let pipes = [io::stdout().as_raw_handle(), io::stderr().as_raw_handle()];
    for pipe in pipes {
        // SAFETY: the child keeps both standard handles open for this test.
        assert_ne!(
            unsafe { SetHandleInformation(pipe, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) },
            0
        );
    }
    isolate_worker_pipes()?;
    for pipe in pipes {
        let mut flags = 0;
        // SAFETY: pipe is still open and flags points to a writable DWORD.
        assert_ne!(unsafe { GetHandleInformation(pipe, &mut flags) }, 0);
        assert_eq!(flags & HANDLE_FLAG_INHERIT, 0);
    }
    println!("reply pipes checked");
    Ok(())
}

// ShellExecute accepts a single UTF-16 target without Explorer's command
// parsing. Callers restrict this to HTTPS, a checked PDF or its directory.
pub fn desktop_open(target: &OsStr) -> io::Result<()> {
    let mut wide: Vec<u16> = target.encode_wide().collect();
    if wide.is_empty() || wide.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    wide.push(0);
    // Initialize a fresh apartment instead of changing the caller's.
    std::thread::Builder::new()
        .spawn(move || {
            // SAFETY: wide is terminated and lives through ShellExecuteW.
            // No command line or working directory is passed to the handler.
            unsafe {
                let flags = COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE;
                if CoInitializeEx(null(), flags as u32) < 0 {
                    return Err(io::ErrorKind::Unsupported.into());
                }
                let result = ShellExecuteW(
                    null_mut(),
                    null(),
                    wide.as_ptr(),
                    null(),
                    null(),
                    SW_SHOWNORMAL,
                );
                CoUninitialize();
                if result as isize <= 32 {
                    return Err(io::ErrorKind::NotFound.into());
                }
                Ok(())
            }
        })?
        .join()
        .map_err(|_| io::ErrorKind::Other)?
}
