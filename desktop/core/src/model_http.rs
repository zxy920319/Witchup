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
    send(url, timeout, active, None, None)
}

pub(crate) fn send(
    url: &url::Url,
    timeout: Duration,
    active: impl Fn() -> bool,
    json: Option<&[u8]>,
    slot: Option<&str>,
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
        "http" if slot.is_none() && url.host_str() == Some("127.0.0.1") => 0,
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
            if json.is_some() {
                w!("POST")
            } else {
                w!("GET")
            },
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
        if json.is_some() {
            check(WinHttpAddRequestHeaders(
                req.0,
                w!("Content-Type: application/json"),
                u32::MAX,
                WINHTTP_ADDREQ_FLAG_ADD,
            ))?;
        }
        let secret = slot.map(authorization).transpose()?;
        if let Some(header) = &secret {
            check(WinHttpAddRequestHeaders(
                req.0,
                header.0.as_ptr(),
                header.0.len() as u32,
                WINHTTP_ADDREQ_FLAG_ADD,
            ))?;
        }
        let (body, len) = json.map_or((null(), 0), |b| (b.as_ptr().cast(), b.len() as u32));
        valid()?;
        check(WinHttpSendRequest(req.0, null(), 0, body, len, len, 0))?;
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
                if secret.as_ref().is_some_and(|s| s.reflected(&data)) {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                return Ok(data);
            }
            if data.len() + n as usize > 256 * 1024 {
                return Err(io::ErrorKind::InvalidData.into());
            }
            data.extend_from_slice(&buf[..n as usize]);
        }
    }
}

const PREFIX: &str = "Authorization: Bearer ";
#[cfg(test)]
mod tests;
struct Secret(Vec<u16>);
impl Secret {
    fn reflected(&self, data: &[u8]) -> bool {
        let token = &self.0[PREFIX.len()..];
        data.windows(token.len())
            .any(|s| s.iter().map(|b| u16::from(*b)).eq(token.iter().copied()))
    }
}
impl Drop for Secret {
    fn drop(&mut self) {
        for unit in &mut self.0 {
            unsafe { std::ptr::write_volatile(unit, 0) }
        }
    }
}
fn authorization(slot: &str) -> io::Result<Secret> {
    use windows_sys::Win32::Security::Credentials::{CRED_TYPE_GENERIC, CredFree, CredReadW};
    let mut entry = null_mut();
    unsafe {
        check(CredReadW(
            wide(slot).as_ptr(),
            CRED_TYPE_GENERIC,
            0,
            &mut entry,
        ))?;
        let n = (*entry).CredentialBlobSize as usize;
        let p = (*entry).CredentialBlob;
        let mut header = Secret(Vec::with_capacity(PREFIX.len() + n / 2));
        header.0.extend(PREFIX.encode_utf16());
        if !p.is_null() && (2..=2560).contains(&n) && n.is_multiple_of(2) {
            for pair in std::slice::from_raw_parts(p, n).as_chunks::<2>().0 {
                header.0.push(u16::from_le_bytes(*pair));
            }
            for i in 0..n {
                std::ptr::write_volatile(p.add(i), 0)
            }
        }
        CredFree(entry.cast());
        if header.0.len() == PREFIX.len()
            || !header.0[PREFIX.len()..]
                .iter()
                .all(|v| (33..=126).contains(v))
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(header)
    }
}
