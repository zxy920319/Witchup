//! Independent, opt-in host transport negative control. No endpoint,
//! authorization material, body or headers can be supplied by a caller.
#![cfg(windows)]
use std::{
    ffi::c_void,
    io,
    ptr::{null, null_mut},
};
use windows_sys::{Win32::Networking::WinHttp::*, core::w};

struct Http(*mut c_void);
impl Drop for Http {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}

fn handle(p: *mut c_void) -> io::Result<Http> {
    if p.is_null() {
        Err(io::Error::last_os_error())
    } else {
        Ok(Http(p))
    }
}

fn check(result: i32) -> io::Result<()> {
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[test]
#[ignore = "explicit one-time anonymous HTTPS request to the official models endpoint"]
fn anonymous_model_origin() -> io::Result<()> {
    // Keep platform TLS and host verification. Reject all redirects. Neither
    // a user's proxy settings nor integrated Windows authentication apply.
    let mut status = 0_u32;
    let mut size = 4;
    unsafe {
        let session = handle(WinHttpOpen(
            w!("Witchup-Transport-Test"),
            WINHTTP_ACCESS_TYPE_NO_PROXY,
            null(),
            null(),
            0,
        ))?;
        check(WinHttpSetTimeouts(session.0, 5000, 5000, 5000, 5000))?;
        let conn = handle(WinHttpConnect(session.0, w!("api.deepseek.com"), 443, 0))?;
        let request = handle(WinHttpOpenRequest(
            conn.0,
            w!("GET"),
            w!("/models"),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let disabled = WINHTTP_DISABLE_AUTHENTICATION
            | WINHTTP_DISABLE_COOKIES
            | WINHTTP_DISABLE_REDIRECTS
            | WINHTTP_DISABLE_KEEP_ALIVE;
        check(WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_DISABLE_FEATURE,
            std::ptr::from_ref(&disabled).cast(),
            4,
        ))?;
        check(WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0))?;
        check(WinHttpReceiveResponse(request.0, null_mut()))?;
        check(WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            std::ptr::from_mut(&mut status).cast(),
            &mut size,
            null_mut(),
        ))?;
    }
    // Never read a response body or infer anything about the tool account.
    println!("fixed_origin_https status={status} anonymous=true");
    assert_eq!(size, 4);
    assert_eq!(status, 401);
    Ok(())
}
