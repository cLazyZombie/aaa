//! loopback TCP 연결의 상대 프로세스와, OS가 붙인 작업 묶음.
//!
//! 로컬 socket은 peer credential을 주지만 TCP는 주지 않는다. 연결의 두 포트로 그 socket을 가진 프로세스를 찾는다.
//! 찾지 못하면 빈 목록이다: 부르는 쪽이 닫힌 쪽으로 정한다(다른 사용자의 프로세스는 읽지 못해 빈다). Windows는 지원하지 않는다.

use std::net::SocketAddrV4;

/// `client`(연결한 쪽 주소)에서 `server` 포트로 난 loopback 연결을 연 프로세스 모두. fd를 나눠 가졌으면 여럿이다.
/// 같은 포트라도 주소가 다르면 다른 연결이다(`127.0.0.2:P`로 남의 `127.0.0.1:P`인 척할 수 없다).
pub fn holders(client: SocketAddrV4, server: u16) -> Vec<u32> {
    #[cfg(target_os = "macos")]
    {
        macos::holders(client, server)
    }
    #[cfg(target_os = "linux")]
    {
        linux::holders(client, server)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (client, server);
        Vec::new()
    }
}

/// OS 감독자가 띄운 작업의 묶음: macOS launchd coalition, Linux cgroup. 자식이 물려받고, 부모를 끊거나 새 세션을 열어도 남는다.
pub fn job(pid: u32) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        macos::coalition(pid).map(|id| id.to_string())
    }
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string(format!("/proc/{pid}/cgroup"))
            .inspect_err(|error| crate::diagnostic::observe(error, "작업 묶음을 읽지 못하면 모름으로 둔다"))
            .ok()
            .filter(|text| !text.trim().is_empty())
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = pid;
        None
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::net::SocketAddrV4;

    /// `<sys/proc_info.h>` `PROC_PIDFDSOCKETINFO`
    const FD_SOCKET: i32 = 3;
    /// `PROC_PIDCOALITIONINFO`: `{ u64 coalition_id[2]; u64 reserved[3] }`
    const COALITION: i32 = 20;
    /// `struct socket_fdinfo`의 크기와 쓰는 칸의 위치. 앞은 `proc_fileinfo`(24) + `vinfo_stat`(136)이다.
    const SIZE: usize = 792;
    const FAMILY: usize = 184;
    const KIND: usize = 256;
    const REMOTE_PORT: usize = 264;
    const LOCAL_PORT: usize = 268;
    const REMOTE_V4: usize = 308;
    const LOCAL_V4: usize = 324;
    /// `SOCKINFO_TCP`
    const KIND_TCP: i32 = 2;

    fn pids() -> Vec<u32> {
        // SAFETY: 빈 버퍼로 부르면 필요한 크기만 돌려준다
        let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
        // 세는 사이에 생긴 프로세스의 자리를 넉넉히 둔다
        let mut out = vec![0i32; usize::try_from(count).unwrap_or(0) + 256];
        let bytes = (out.len() * size_of::<i32>()) as i32;
        // SAFETY: 버퍼 크기를 바이트로 알린다
        let got = unsafe { libc::proc_listallpids(out.as_mut_ptr().cast(), bytes) };
        out.truncate(usize::try_from(got).unwrap_or(0));
        out.into_iter().filter_map(|p| u32::try_from(p).ok()).filter(|p| *p > 0).collect()
    }

    fn sockets(pid: u32) -> Vec<i32> {
        let entry = size_of::<libc::proc_fdinfo>();
        // SAFETY: 빈 버퍼로 부르면 필요한 크기만 돌려준다
        let need = unsafe { libc::proc_pidinfo(pid as i32, libc::PROC_PIDLISTFDS, 0, std::ptr::null_mut(), 0) };
        let Some(need) = usize::try_from(need).ok().filter(|n| *n > 0) else { return Vec::new() };
        let mut fds: Vec<libc::proc_fdinfo> = Vec::with_capacity(need / entry + 32);
        let bytes = (fds.capacity() * entry) as i32;
        // SAFETY: 버퍼 크기를 바이트로 알리고 채운 만큼만 길이로 잡는다
        let got = unsafe { libc::proc_pidinfo(pid as i32, libc::PROC_PIDLISTFDS, 0, fds.as_mut_ptr().cast(), bytes) };
        let got = usize::try_from(got).unwrap_or(0) / entry;
        // SAFETY: 커널이 앞의 `got`개를 채웠다
        unsafe { fds.set_len(got.min(fds.capacity())) };
        fds.into_iter().filter(|f| f.proc_fdtype == libc::PROX_FDTYPE_SOCKET as u32).map(|f| f.proc_fd).collect()
    }

    fn matches(pid: u32, fd: i32, client: SocketAddrV4, server: u16) -> bool {
        let mut buf = [0u64; SIZE / 8];
        // SAFETY: 버퍼 크기를 그대로 알린다
        let got = unsafe { libc::proc_pidfdinfo(pid as i32, fd, FD_SOCKET, buf.as_mut_ptr().cast(), SIZE as i32) };
        if got != SIZE as i32 {
            return false;
        }
        // SAFETY: 위에서 채운 SIZE 바이트를 바이트로 본다
        let raw = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), SIZE) };
        let int = |at: usize| i32::from_ne_bytes(raw[at..at + 4].try_into().unwrap());
        let port = |at: usize| u16::from_be_bytes([raw[at], raw[at + 1]]);
        int(KIND) == KIND_TCP
            && matches!(int(FAMILY), libc::AF_INET | libc::AF_INET6)
            && port(LOCAL_PORT) == client.port()
            && port(REMOTE_PORT) == server
            && raw[LOCAL_V4..LOCAL_V4 + 4] == client.ip().octets()
            && raw[REMOTE_V4] == 127
    }

    pub(super) fn holders(client: SocketAddrV4, server: u16) -> Vec<u32> {
        pids().into_iter().filter(|p| sockets(*p).into_iter().any(|fd| matches(*p, fd, client, server))).collect()
    }

    pub(super) fn coalition(pid: u32) -> Option<u64> {
        let mut info = [0u64; 5];
        let size = size_of_val(&info) as i32;
        // SAFETY: 버퍼 크기를 그대로 알린다
        let got = unsafe { libc::proc_pidinfo(pid as i32, COALITION, 0, info.as_mut_ptr().cast(), size) };
        (got == size && info[0] != 0).then_some(info[0])
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::net::SocketAddrV4;

    /// `/proc/net/tcp*` 한 줄에서 이 연결의 inode
    pub(super) fn inode(line: &str, client: SocketAddrV4, server: u16) -> Option<&str> {
        let cols: Vec<&str> = line.split_whitespace().collect();
        let end = |s: &str| {
            let (ip, port) = s.split_once(':')?;
            // 주소는 네트워크 순서 바이트를 host 순서 32비트로 적는다(v4-mapped는 끝 8자리)
            let v4 = u32::from_str_radix(ip.get(ip.len().checked_sub(8)?..)?, 16).ok()?.to_ne_bytes();
            Some((v4, u16::from_str_radix(port, 16).ok()?))
        };
        let (local, remote) = (end(cols.get(1)?)?, end(cols.get(2)?)?);
        let ours = local == (client.ip().octets(), client.port()) && remote.0[0] == 127 && remote.1 == server;
        ours.then_some(*cols.get(9)?).filter(|i| *i != "0")
    }

    pub(super) fn holders(client: SocketAddrV4, server: u16) -> Vec<u32> {
        let tables = ["/proc/net/tcp", "/proc/net/tcp6"].map(|p| std::fs::read_to_string(p).unwrap_or_default());
        let want: Vec<String> = tables
            .iter()
            .flat_map(|t| t.lines().skip(1))
            .filter_map(|l| inode(l, client, server))
            .map(|i| format!("socket:[{i}]"))
            .collect();
        if want.is_empty() {
            return Vec::new();
        }
        let Ok(procs) = std::fs::read_dir("/proc") else { return Vec::new() };
        procs
            .flatten()
            .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
            .filter(|pid| {
                std::fs::read_dir(format!("/proc/{pid}/fd")).is_ok_and(|fds| {
                    fds.flatten().any(|fd| {
                        std::fs::read_link(fd.path()).is_ok_and(|l| want.iter().any(|w| l.as_os_str() == w.as_str()))
                    })
                })
            })
            .collect()
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod tests {
    use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream};

    /// 실제 연결로 구조체 위치를 확인한다: 연결한 쪽만 찾고, 받은 쪽·닫은 연결·다른 포트는 찾지 않는다
    #[test]
    fn finds_only_the_connecting_process() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let server = listener.local_addr().unwrap().port();
        let stream = TcpStream::connect(("127.0.0.1", server)).unwrap();
        let SocketAddr::V4(client) = stream.local_addr().unwrap() else { panic!("IPv4가 아니다") };
        let (_accepted, _) = listener.accept().unwrap();
        assert_eq!(super::holders(client, server), vec![std::process::id()]);
        assert!(super::holders(client, server.wrapping_add(1)).is_empty());
        let twin = SocketAddrV4::new(Ipv4Addr::new(127, 0, 0, 2), client.port());
        assert!(super::holders(twin, server).is_empty(), "같은 포트의 다른 주소");
        drop(stream);
        assert!(super::holders(client, server).is_empty(), "닫은 연결");
    }

    #[test]
    fn children_inherit_the_job() {
        let mut child = std::process::Command::new("sleep").arg("30").spawn().unwrap();
        let (mine, theirs) = (super::job(std::process::id()), super::job(child.id()));
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(mine.is_some());
        assert_eq!(mine, theirs);
    }
}
