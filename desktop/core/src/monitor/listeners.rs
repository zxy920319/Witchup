//! Passive local listener observations only. Do not retain addresses or PIDs.
use std::mem::{offset_of, size_of};
use windows_sys::Win32::{
    Foundation::ERROR_INSUFFICIENT_BUFFER,
    NetworkManagement::IpHelper::*,
    Networking::WinSock::{AF_INET, AF_INET6},
};

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub(super) struct Listener {
    port: u16,
    listening: Option<bool>,
}

fn table(family: u16, ports: [u16; 2]) -> Option<[bool; 2]> {
    let (header, stride, field) = match family {
        AF_INET => (
            offset_of!(MIB_TCPTABLE_OWNER_PID, table),
            size_of::<MIB_TCPROW_OWNER_PID>(),
            offset_of!(MIB_TCPROW_OWNER_PID, dwLocalPort),
        ),
        AF_INET6 => (
            offset_of!(MIB_TCP6TABLE_OWNER_PID, table),
            size_of::<MIB_TCP6ROW_OWNER_PID>(),
            offset_of!(MIB_TCP6ROW_OWNER_PID, dwLocalPort),
        ),
        _ => return None,
    };
    let query = |ptr, len: &mut u32| unsafe {
        GetExtendedTcpTable(ptr, len, 0, family.into(), TCP_TABLE_OWNER_PID_LISTENER, 0)
    };
    let mut bytes = 0;
    if query(std::ptr::null_mut(), &mut bytes) != ERROR_INSUFFICIENT_BUFFER
        || !(4..=1048576).contains(&bytes)
    {
        return None;
    }
    // Both Windows table layouts use DWORD alignment. Check every offset against
    // the allocated buffer and reject a partial result if the table grew.
    let mut words = vec![0u32; (bytes as usize).div_ceil(4)];
    if query(words.as_mut_ptr().cast(), &mut bytes) != 0 {
        return None;
    }
    let count = words[0] as usize;
    if header.checked_add(count.checked_mul(stride)?)? > bytes as usize {
        return None;
    }
    let mut found = [false; 2];
    for i in 0..count {
        let port = u16::from_be(*words.get((header + i * stride + field) / 4)? as u16);
        for (index, target) in ports.iter().enumerate() {
            found[index] |= port == *target;
        }
    }
    Some(found)
}
fn combine(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    match (a, b) {
        (Some(true), _) | (_, Some(true)) => Some(true),
        (Some(false), Some(false)) => Some(false),
        _ => None,
    }
}
pub(super) fn sample() -> [Listener; 2] {
    let ports = [11434, 8188];
    let v4 = table(AF_INET, ports);
    let v6 = table(AF_INET6, ports);
    [0, 1].map(|i| Listener {
        port: ports[i],
        listening: combine(v4.map(|r| r[i]), v6.map(|r| r[i])),
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn listening_socket_without_application() {
        let socket = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = socket.local_addr().unwrap().port();
        assert_eq!(table(AF_INET, [port, 0]), Some([true, false]));
        assert_eq!(combine(Some(false), None), None);
        assert_eq!(combine(None, Some(true)), Some(true));
        assert_eq!(combine(Some(false), Some(false)), Some(false));
    }
}
