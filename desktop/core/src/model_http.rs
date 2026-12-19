//! Native-only, single destination. No system proxy, redirects, cookies or Windows login.
use std::{
    ffi::c_void,
    io,
    ptr::{null, null_mut},
    time::{Duration, Instant},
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
fn check(n: i32) -> io::Result<()> {
    if n == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
pub(crate) fn request(
    url: &url::Url,
    timeout: Duration,
    active: impl Fn() -> bool,
) -> io::Result<Vec<u8>> {
    let deadline = Instant::now() + timeout;
    let ms = timeout.as_millis() as i32;
    let host = wide(url.host_str().ok_or(io::ErrorKind::InvalidInput)?);
    let path = wide(url.path());
    let port = url
        .port_or_known_default()
        .ok_or(io::ErrorKind::InvalidInput)?;
    let flags = match url.scheme() {
        "https" => WINHTTP_FLAG_SECURE,
        "http" if url.host_str() == Some("127.0.0.1") => 0,
        _ => return Err(io::ErrorKind::InvalidInput.into()),
    };
    let valid = || {
        if active() && Instant::now() < deadline {
            Ok(())
        } else {
            Err(io::Error::from(io::ErrorKind::Interrupted))
        }
    };
    valid()?;
    unsafe {
        let session = handle(WinHttpOpen(
            w!("Witchup-Desktop"),
            WINHTTP_ACCESS_TYPE_NO_PROXY,
            null(),
            null(),
            0,
        ))?;
        check(WinHttpSetTimeouts(session.0, ms, ms, ms, ms))?;
        let conn = handle(WinHttpConnect(session.0, host.as_ptr(), port, 0))?;
        let req = handle(WinHttpOpenRequest(
            conn.0,
            w!("GET"),
            path.as_ptr(),
            null(),
            null(),
            null(),
            flags,
        ))?;
        let disabled = WINHTTP_DISABLE_AUTHENTICATION
            | WINHTTP_DISABLE_COOKIES
            | WINHTTP_DISABLE_REDIRECTS
            | WINHTTP_DISABLE_KEEP_ALIVE;
        check(WinHttpSetOption(
            req.0,
            WINHTTP_OPTION_DISABLE_FEATURE,
            std::ptr::from_ref(&disabled).cast(),
            4,
        ))?;
        valid()?;
        check(WinHttpSendRequest(req.0, null(), 0, null(), 0, 0, 0))?;
        check(WinHttpReceiveResponse(req.0, null_mut()))?;
        let mut status = 0u32;
        let mut size = 4;
        check(WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            std::ptr::from_mut(&mut status).cast(),
            &mut size,
            null_mut(),
        ))?;
        if status != 200 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let mut data = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            valid()?;
            let mut n = 0;
            check(WinHttpReadData(
                req.0,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut n,
            ))?;
            valid()?;
            if n == 0 {
                return Ok(data);
            }
            if data.len() + n as usize > 256 * 1024 {
                return Err(io::ErrorKind::InvalidData.into());
            }
            data.extend_from_slice(&buf[..n as usize]);
        }
    }
}
