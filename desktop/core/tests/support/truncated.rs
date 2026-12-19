use std::{
    fs,
    io::{Read, Write},
    os::windows::io::FromRawHandle,
};
use witchup_core::Result;
pub fn broken_worker() -> Result<()> {
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    let mut request = [0; 32];
    for n in 0..2 {
        input.read_exact(&mut request)?;
        let handle = u64::from_le_bytes(request[24..].try_into()?);
        let file = unsafe { fs::File::from_raw_handle(handle as *mut _) };
        let mut reply = [0; 72];
        reply[..24].copy_from_slice(&request[..24]);
        reply[24..32].copy_from_slice(&file.metadata()?.len().to_le_bytes());
        output.write_all(&reply[..if n == 0 { 72 } else { 18 }])?;
        output.flush()?;
    }
    std::process::exit(42)
}
