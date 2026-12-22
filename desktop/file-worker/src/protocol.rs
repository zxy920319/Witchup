use crate::Worker;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, Read, Write},
    os::windows::io::{AsRawHandle, FromRawHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::Storage::FileSystem::*;
// The reader owns only a clone of the reply pipe. It never sees a path,
// a grant or an input handle. Only the host validates and publishes frames.
pub(crate) struct Replies {
    rx: std::sync::mpsc::Receiver<io::Result<[u8; 72]>>,
    reader: std::thread::JoinHandle<()>,
}
impl Replies {
    pub(crate) fn start(mut pipe: io::PipeReader) -> io::Result<Self> {
        let (tx, rx) = std::sync::mpsc::sync_channel(32);
        let reader = std::thread::Builder::new()
            .name("worker replies".into())
            .spawn(move || {
                loop {
                    let mut frame = [0; 72];
                    if let Err(e) = pipe.read_exact(&mut frame) {
                        let _ = tx.send(Err(e));
                        break;
                    }
                    if tx.send(Ok(frame)).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self { rx, reader })
    }
    // Called only after the writer's process has exited. Release any bounded
    // send before joining, even when the host discarded a partial batch.
    pub(crate) fn close(self) {
        drop(self.rx);
        let _ = self.reader.join();
    }
}

// A path, shell command, or caller-selected destination is never a valid request.
pub const MAGIC: &[u8; 4] = b"WF01";
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub job: u64,
    pub sequence: u64,
    pub hash: bool,
}
#[derive(Debug)]
pub struct Response {
    pub logical: u64,
    pub allocated: Option<u64>,
    pub digest: Option<[u8; 32]>,
}
fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}
fn num(frame: &[u8], i: usize) -> u64 {
    u64::from_le_bytes(frame[i..i + 8].try_into().unwrap())
}
impl Request {
    fn frame(self) -> [u8; 32] {
        let mut b = [0; 32];
        b[..4].copy_from_slice(MAGIC);
        b[4] = u8::from(self.hash);
        b[8..16].copy_from_slice(&self.job.to_le_bytes());
        b[16..24].copy_from_slice(&self.sequence.to_le_bytes());
        b
    }
}
impl Worker {
    /// Discard the worker on any IO or protocol error.
    pub fn inspect(
        &mut self,
        req: Request,
        file: &File,
        live: impl Fn() -> bool,
    ) -> io::Result<Response> {
        self.inspect_batch(&[(req, file)], live)?
            .pop()
            .ok_or_else(invalid)
    }
    /// One bounded batch in flight. All handles are reduced individually.
    /// The caller must drop this job on error, including a partial reply.
    pub fn inspect_batch(
        &mut self,
        items: &[(Request, &File)],
        live: impl Fn() -> bool,
    ) -> io::Result<Vec<Response>> {
        self.inspect_with_timeout(items, live, Duration::from_secs(60))
    }

    /// Allow large models time to stream while keeping cancellation responsive.
    pub fn inspect_candidate(
        &mut self,
        req: Request,
        file: &File,
        live: impl Fn() -> bool,
    ) -> io::Result<Response> {
        let seconds = (60 + file.metadata()?.len() / (16 << 20)).min(3600);
        self.inspect_with_timeout(&[(req, file)], live, Duration::from_secs(seconds))?
            .pop()
            .ok_or_else(invalid)
    }

    fn inspect_with_timeout(
        &mut self,
        items: &[(Request, &File)],
        live: impl Fn() -> bool,
        timeout: Duration,
    ) -> io::Result<Vec<Response>> {
        if items.is_empty()
            || items.len() > 32
            || items
                .windows(2)
                .any(|p| p[0].0.job != p[1].0.job || p[0].0.sequence >= p[1].0.sequence)
        {
            return Err(invalid());
        }
        let mut wire = Vec::with_capacity(32 * items.len());
        for &(req, file) in items {
            if !live() {
                self.stop()?;
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            let mut msg = req.frame();
            msg[24..].copy_from_slice(&self.share_read(file, req.hash)?.to_le_bytes());
            wire.extend_from_slice(&msg);
        }
        if !live() {
            self.stop()?;
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        if self.replies.is_none() {
            self.replies = Some(Replies::start(self.output.try_clone()?)?);
        }
        self.input.write_all(&wire)?;
        let mut replies = Vec::with_capacity(items.len());
        for &(req, file) in items {
            replies.push(self.receive(req, file, &live, timeout)?);
        }
        Ok(replies)
    }
    fn receive(
        &self,
        req: Request,
        file: &File,
        live: &impl Fn() -> bool,
        timeout: Duration,
    ) -> io::Result<Response> {
        let msg = req.frame();
        let start = Instant::now();
        let rx = &self.replies.as_ref().ok_or_else(invalid)?.rx;
        let reply = loop {
            if !live() {
                self.stop()?;
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            if start.elapsed() > timeout {
                self.stop()?;
                return Err(io::ErrorKind::TimedOut.into());
            }
            match rx.recv_timeout(Duration::from_millis(2)) {
                Ok(response) => break response?,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(io::ErrorKind::BrokenPipe.into());
                }
            }
        };
        if !live() {
            self.stop()?;
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        if reply[..24] != msg[..24] {
            return Err(invalid());
        }
        let allocated = num(&reply, 32);
        let logical = num(&reply, 24);
        if logical != file.metadata()?.len() {
            return Err(invalid());
        }
        Ok(Response {
            logical,
            allocated: (allocated != u64::MAX).then_some(allocated),
            digest: req.hash.then(|| reply[40..].try_into().unwrap()),
        })
    }
    pub fn finish(mut self) -> io::Result<()> {
        self.input.write_all(&[0; 32])?;
        if self.wait(5000)? != 0 {
            return Err(invalid());
        }
        Ok(())
    }
}

pub fn serve() -> io::Result<()> {
    let mut reader = io::stdin().lock();
    let mut writer = io::stdout().lock();
    let mut last = None;
    loop {
        let mut buf = [0; 32];
        reader.read_exact(&mut buf)?;
        if buf == [0; 32] {
            return Ok(());
        }
        let req = Request {
            job: num(&buf, 8),
            sequence: num(&buf, 16),
            hash: buf[4] == 1,
        };
        let handle = num(&buf, 24);
        if req.frame()[..24] != buf[..24]
            || req.job == 0
            || handle == 0
            || handle >= isize::MAX as u64
            || last.is_some_and(|(job, seq)| req.job != job || req.sequence <= seq)
        {
            return Err(invalid());
        }
        last = Some((req.job, req.sequence));
        // The trusted host duplicates one disk file per frame into this child.
        let mut file = unsafe { File::from_raw_handle(handle as *mut _) };
        let m = file.metadata()?;
        if !m.is_file() {
            return Err(invalid());
        }
        let mut info = FILE_STANDARD_INFO::default();
        let ok = unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileStandardInfo,
                std::ptr::from_mut(&mut info).cast(),
                std::mem::size_of_val(&info) as u32,
            )
        };
        let allocated = if ok != 0 && info.AllocationSize >= 0 {
            info.AllocationSize as u64
        } else {
            u64::MAX
        };
        let mut reply = [0; 72];
        reply[..24].copy_from_slice(&buf[..24]);
        reply[24..32].copy_from_slice(&m.len().to_le_bytes());
        reply[32..40].copy_from_slice(&allocated.to_le_bytes());
        if req.hash {
            let mut hash = Sha256::new();
            if io::copy(&mut file, &mut hash)? != m.len() {
                return Err(invalid());
            }
            reply[40..].copy_from_slice(&hash.finalize());
        }
        drop(file);
        writer.write_all(&reply)?;
        writer.flush()?;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replies_preserve_split_frames_and_reject_truncation() -> io::Result<()> {
        let (pipe, mut writer) = io::pipe()?;
        let reader = Replies::start(pipe)?;
        writer.write_all(&[5; 70])?;
        assert!(reader.rx.recv_timeout(Duration::from_millis(10)).is_err());
        writer.write_all(&[5; 2])?;
        writer.write_all(&[6; 71])?;
        drop(writer);
        assert_eq!(
            reader.rx.recv_timeout(Duration::from_secs(2)).unwrap()?,
            [5; 72]
        );
        assert!(
            reader
                .rx
                .recv_timeout(Duration::from_secs(2))
                .unwrap()
                .is_err()
        );
        reader.close();
        Ok(())
    }
    #[test]
    fn queued_replies_can_be_discarded_on_stop() -> io::Result<()> {
        let (pipe, mut writer) = io::pipe()?;
        let reader = Replies::start(pipe)?;
        for n in 0..33 {
            writer.write_all(&[n; 72])?;
        }
        drop(writer);
        reader.close();
        Ok(())
    }
}
