use super::Failure;
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    process::Child,
};
use windows_sys::Win32::{
    Foundation::{HANDLE, WAIT_TIMEOUT},
    Security::{
        GetTokenInformation, TOKEN_QUERY, TOKEN_STATISTICS, TokenSessionId, TokenStatistics,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken, WaitForSingleObject},
};

pub(super) fn identity(process: HANDLE) -> Result<[u8; 16], Failure> {
    let mut raw = std::ptr::null_mut();
    // SAFETY: process is borrowed for this call. On success we own the
    // query-only token and close it on every return path.
    let token = unsafe {
        if OpenProcessToken(process, TOKEN_QUERY, &mut raw) == 0 {
            return Err(Failure::Denied);
        }
        OwnedHandle::from_raw_handle(raw)
    };
    let mut stats = TOKEN_STATISTICS::default();
    let mut session = 0u32;
    for (class, buffer, len) in [
        (
            TokenStatistics,
            std::ptr::addr_of_mut!(stats).cast(),
            size_of_val(&stats),
        ),
        (
            TokenSessionId,
            std::ptr::addr_of_mut!(session).cast(),
            size_of_val(&session),
        ),
    ] {
        let mut written = 0;
        // SAFETY: each buffer matches its fixed-size token information class.
        if unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                class,
                buffer,
                len as u32,
                &mut written,
            )
        } == 0
            || written as usize != len
        {
            return Err(Failure::Denied);
        }
    }
    let mut key = [0; 16];
    key[..4].copy_from_slice(&stats.AuthenticationId.LowPart.to_le_bytes());
    key[4..8].copy_from_slice(&stats.AuthenticationId.HighPart.to_le_bytes());
    key[8..12].copy_from_slice(&session.to_le_bytes());
    if key[..8] == [0; 8] {
        return Err(Failure::Denied);
    }
    Ok(key)
}

/// Only for a peer launched by the host over its own inherited handles.
/// A matching logon and terminal session never grants project access.
/// Do not substitute a PID supplied in a message for this process handle.
pub fn local_session(peer: &Child) -> Result<[u8; 16], Failure> {
    // SAFETY: the borrowed process handle remains open for the zero-time poll.
    if unsafe { WaitForSingleObject(peer.as_raw_handle(), 0) } != WAIT_TIMEOUT {
        return Err(Failure::Offline);
    }
    let remote = identity(peer.as_raw_handle())?;
    // SAFETY: the pseudo-handle is borrowed and never closed.
    let host = identity(unsafe { GetCurrentProcess() })?;
    if host != remote {
        return Err(Failure::Denied);
    }
    Ok(remote)
}
