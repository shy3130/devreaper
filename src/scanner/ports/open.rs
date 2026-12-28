use super::{Binding, read_bindings};
use crate::i18n::tr;
use std::net::{IpAddr, Ipv4Addr};

/// The exact binding selected in the monitor. Never accept a URL from a client.
#[derive(Clone, Copy, serde::Deserialize)]
pub(crate) struct OpenTarget {
    pub port: u16,
    pub pid: u32,
    pub address: IpAddr,
    pub started_at: u64,
}

fn local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip == Ipv4Addr::LOCALHOST || ip.is_unspecified(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unspecified(),
    }
}

impl OpenTarget {
    pub fn verified_url(self) -> Result<String, String> {
        if self.port == 0
            || self.pid == 0
            || self.pid == std::process::id()
            || self.started_at == 0
            || !local(self.address)
        {
            return Err(super::stop::changed());
        }
        let bindings = read_bindings()?;
        self.resolve(&bindings, crate::platform::ports::start_id(self.pid))
    }

    fn resolve(self, bindings: &[Binding], start: Option<u64>) -> Result<String, String> {
        if start != Some(self.started_at)
            || !bindings.iter().any(|(addr, pid)| {
                *pid == Some(self.pid) && addr.port() == self.port && addr.ip() == self.address
            })
        {
            return Err(super::stop::changed());
        }

        // localhost can resolve to either address family. Do not use 127.0.0.1
        // as a shortcut: the Web console's cookie is shared across its ports.
        if bindings.iter().any(|(addr, pid)| {
            addr.port() == self.port
                && local(addr.ip())
                && *pid != Some(self.pid)
                && (self.address.is_ipv4() || addr.is_ipv6())
        }) {
            return Err(tr(
                "多个进程共用此端口，无法确定打开的是哪一个。请核对监听地址。",
                "Multiple processes share this port. Check the listening address before opening.",
            )
            .into());
        }
        let host = if self.address.is_ipv6() {
            "[::1]"
        } else {
            "localhost"
        };
        Ok(format!("http://{host}:{}", self.port))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(address: &str, pid: u32) -> Binding {
        ((address.parse::<IpAddr>().unwrap(), 5173).into(), Some(pid))
    }

    fn target(address: &str) -> OpenTarget {
        OpenTarget {
            port: 5173,
            pid: 42,
            started_at: 123,
            address: address.parse().unwrap(),
        }
    }

    #[test]
    fn only_the_selected_listener_can_be_opened() {
        for (address, host) in [
            ("127.0.0.1", "localhost"),
            ("0.0.0.0", "localhost"),
            ("::1", "[::1]"),
            ("::", "[::1]"),
        ] {
            let selected = target(address);
            let bindings = [row(address, 42)];
            assert_eq!(
                selected.resolve(&bindings, Some(123)).unwrap(),
                format!("http://{host}:5173")
            );
            assert!(selected.resolve(&bindings, Some(124)).is_err());
            assert!(selected.resolve(&bindings, None).is_err());
            assert!(selected.resolve(&[row(address, 11)], Some(123)).is_err());
            assert!(
                selected
                    .resolve(&[bindings[0], row(address, 11)], Some(123))
                    .is_err()
            );
        }
        assert!(target("192.168.1.2").verified_url().is_err());
        assert!(
            OpenTarget {
                pid: std::process::id(),
                ..target("::1")
            }
            .verified_url()
            .is_err()
        );
    }

    #[test]
    fn never_switch_addresses_or_hand_localhost_to_a_different_process() {
        let v4 = row("127.0.0.1", 42);
        let v6 = row("::1", 42);
        assert!(target("::1").resolve(&[v4], Some(123)).is_err());
        assert!(target("127.0.0.1").resolve(&[v6], Some(123)).is_err());
        assert!(target("0.0.0.0").resolve(&[v4], Some(123)).is_err());
        assert!(
            target("::1")
                .resolve(&[row("127.0.0.1", 11)], Some(123))
                .is_err()
        );
        assert!(
            target("127.0.0.1")
                .resolve(&[v4, row("::1", 11)], Some(123))
                .is_err()
        );
        assert!(
            target("::1")
                .resolve(&[v6, row("127.0.0.1", 11)], Some(123))
                .is_ok()
        );
        assert!(target("127.0.0.1").resolve(&[v4, v6], Some(123)).is_ok());
    }
}
