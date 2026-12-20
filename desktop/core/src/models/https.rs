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

use crate::Result;
fn endpoint(url: &str) -> Result<(&str, &str)> {
    let (host, path) = url
        .strip_prefix("https://")
        .and_then(|v| v.split_once('/'))
        .ok_or("https required")?;
    if url.len() > 16384
        || url.contains(['\\', '#'])
        || !url.bytes().all(|b| b.is_ascii_graphic())
        || !(host == "huggingface.co"
            || host.ends_with(".huggingface.co")
            || host.ends_with(".hf.co"))
        || !host.split('.').all(|label| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
        || path.starts_with('/')
        || path.contains("..")
    {
        return Err("unexpected redirect".into());
    }
    Ok((host, path))
}
pub(crate) fn fetch(
    source: &str,
    mut sink: impl FnMut(&[u8]) -> Result<()>,
    live: &dyn Fn() -> bool,
) -> Result<()> {
    let mut url = source.to_owned();
    let start = std::time::Instant::now();
    let active = || live() && start.elapsed().as_secs() < 3600;
    for _ in 0..5 {
        if !active() {
            return Err("revoked".into());
        }
        let (host, path) = endpoint(&url)?;
        let server = host.encode_utf16().chain([0]).collect::<Vec<_>>();
        let route = format!("/{path}")
            .encode_utf16()
            .chain([0])
            .collect::<Vec<_>>();
        let mut status = 0_u32;
        let mut size = 4;
        unsafe {
            let session = handle(WinHttpOpen(
                w!("Witchup-Models"),
                WINHTTP_ACCESS_TYPE_NO_PROXY,
                null(),
                null(),
                0,
            ))?;
            check(WinHttpSetTimeouts(session.0, 5000, 5000, 5000, 5000))?;
            let conn = handle(WinHttpConnect(session.0, server.as_ptr(), 443, 0))?;
            let request = handle(WinHttpOpenRequest(
                conn.0,
                w!("GET"),
                route.as_ptr(),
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

            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                let mut location = vec![0u16; 16385];
                let mut len = (location.len() * 2) as u32;
                check(WinHttpQueryHeaders(
                    request.0,
                    WINHTTP_QUERY_LOCATION,
                    null(),
                    location.as_mut_ptr().cast(),
                    &mut len,
                    null_mut(),
                ))?;
                let next = String::from_utf16(&location[..len as usize / 2])?;
                url = if next.starts_with('/') && !next.starts_with("//") {
                    format!("https://{host}{next}")
                } else {
                    next
                };
                continue;
            }
            if status != 200 {
                return Err("public source unavailable".into());
            }
            let mut buffer = vec![0u8; 65536];
            while active() {
                let mut n = 0;
                check(WinHttpReadData(
                    request.0,
                    buffer.as_mut_ptr().cast(),
                    buffer.len() as u32,
                    &mut n,
                ))?;
                if n == 0 {
                    return Ok(());
                }
                sink(&buffer[..n as usize])?;
            }
            return Err("interrupted".into());
        }
    }
    Err("redirect limit".into())
}
#[cfg(test)]
#[test]
fn reject_redirects() {
    for url in [
        "http://huggingface.co/demo",
        "https://evil.conthf.co/demo",
        "https://huggingface.co@elsewhere.org/test",
        "https://outside.org@cdn.hf.co/path",
        "https://cdn.hf.co:9443/test",
        "https://huggingface.co.evil.org/test",
        "https://huggingface.co/../x",
        "https://cdn.hf.co/\\evil.org",
    ] {
        assert!(endpoint(url).is_err())
    }
    assert!(endpoint("https://cdn.hf.co/path?temporary=value").is_ok());
}
