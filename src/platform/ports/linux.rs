use super::Binding;
use std::collections::HashMap;
use std::fs;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;

#[cfg(target_os = "linux")]
pub(crate) fn bindings() -> io::Result<Vec<Binding>> {
    read_proc(Path::new("/proc"))
}

fn parse_listener(line: &str) -> Option<(u64, SocketAddr)> {
    let mut fields = line.split_whitespace();
    let (ip, port) = fields.nth(1)?.split_once(':')?;
    // TCP_LISTEN is 0A in the state column.
    if fields.nth(1)? != "0A" {
        return None;
    }
    let inode = fields.nth(5)?.parse().ok()?;
    // procfs prints each native-endian 32-bit word as hex, including for IPv6.
    let word = |start| {
        Some(
            u32::from_str_radix(ip.get(start..start + 8)?, 16)
                .ok()?
                .to_ne_bytes(),
        )
    };
    let addr = match ip.len() {
        8 => IpAddr::from(word(0)?),
        32 => {
            let mut octets = [0; 16];
            for (i, bytes) in octets.chunks_mut(4).enumerate() {
                bytes.copy_from_slice(&word(i * 8)?);
            }
            IpAddr::from(octets)
        }
        _ => return None,
    };
    Some((
        inode,
        SocketAddr::new(addr, u16::from_str_radix(port, 16).ok()?),
    ))
}

fn read_proc(root: &Path) -> io::Result<Vec<Binding>> {
    let mut sockets = HashMap::new();
    let mut read_table = false;
    for table in ["net/tcp", "net/tcp6"] {
        match fs::read_to_string(root.join(table)) {
            Ok(text) => {
                read_table = true;
                sockets.extend(text.lines().filter_map(parse_listener));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        }
    }
    if !read_table {
        return Err(io::Error::new(io::ErrorKind::NotFound, "/proc/net/tcp"));
    }
    if sockets.is_empty() {
        return Ok(Vec::new());
    }

    // Several workers can inherit one listening socket. Keep every owner;
    // if procfs hides the descriptors we can still show the port.
    let mut rows = Vec::new();
    let mut owned = std::collections::HashSet::new();
    for process in fs::read_dir(root)?.flatten() {
        let Ok(pid) = process.file_name().to_string_lossy().parse() else {
            continue;
        };
        let Ok(fds) = fs::read_dir(process.path().join("fd")) else {
            continue;
        };
        for fd in fds.flatten() {
            let Ok(link) = fs::read_link(fd.path()) else {
                continue;
            };
            if let Some(inode) = link
                .to_str()
                .and_then(|s| s.strip_prefix("socket:[")?.strip_suffix(']'))
                .and_then(|s| s.parse::<u64>().ok())
                && let Some(&addr) = sockets.get(&inode)
            {
                owned.insert(inode);
                rows.push((addr, Some(pid)));
            }
        }
    }
    for (inode, addr) in sockets {
        if !owned.contains(&inode) {
            rows.push((addr, None));
        }
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn procfs_decodes_ipv4_ipv6_and_keeps_only_listeners() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("net")).unwrap();
        let v4 = u32::from_ne_bytes([127, 0, 0, 1]);
        let last = u32::from_ne_bytes([0, 0, 0, 1]);
        fs::write(root.join("net/tcp"), format!(
            "sl local_address rem_address st\n0: {v4:08X}:1F90 0:0 0A 0:0 0:0 0 501 0 123 1\n1: {v4:08X}:1F91 0:0 01 0:0 0:0 0 501 0 456 1\n"
        )).unwrap();
        fs::write(
            root.join("net/tcp6"),
            format!("2: 000000000000000000000000{last:08X}:0BB8 0:0 0A 0:0 0:0 0 501 0 789 1\n"),
        )
        .unwrap();
        let mut expected = vec![("[::1]:3000".parse().unwrap(), None)];
        #[cfg(unix)]
        for pid in [10, 11] {
            let fds = root.join(format!("{pid}/fd"));
            fs::create_dir_all(&fds).unwrap();
            std::os::unix::fs::symlink("socket:[123]", fds.join("3")).unwrap();
            expected.push(("127.0.0.1:8080".parse().unwrap(), Some(pid)));
        }
        #[cfg(not(unix))]
        expected.push(("127.0.0.1:8080".parse().unwrap(), None));
        let mut rows = read_proc(root).unwrap();
        rows.sort();
        expected.sort();
        assert_eq!(rows, expected);
    }
}
