//! Whose requests are answered, by the `Host` a request names.
//!
//! The routes hold the repository's structure, and a page on the web can reach a server on this
//! machine: it points a name of its own at 127.0.0.1 (DNS rebinding), and the browser then takes
//! the two for one origin. What it cannot do is change the `Host` its requests carry, which is
//! that name. So only the names the server was started for are answered.
//!
//! The port is left out of it on purpose. It would refuse a port forwarded from another number
//! (`ssh -L 8080:localhost:4321`, a container's `-p`), and it would stop no one: a rebound page is
//! served from whichever port it likes, and it is its name that gives it away.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

pub struct Hosts {
    /// Lowercase, without brackets.
    names: Vec<String>,
    addresses: Vec<IpAddr>,
    /// Bound to every address there is, so asked for by any of them. An address cannot be
    /// rebound: a page is only ever at one when that is where it came from.
    any_address: bool,
}

fn plain(host: &str) -> String {
    let host = host
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(host);
    host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase()
}

/// The name in `name`, `name:port` or `[address]:port`.
fn without_port(host: &str) -> Option<&str> {
    let (name, port) = match host.rfind(']') {
        Some(at) => host.split_at_checked(at + 1)?,
        None => host.split_at_checked(host.find(':').unwrap_or(host.len()))?,
    };
    let digits = port.strip_prefix(':').unwrap_or(port);
    let is_port = port.is_empty()
        || (digits.len() < port.len() && digits.bytes().all(|one| one.is_ascii_digit()));
    (is_port && !name.is_empty()).then_some(name)
}

impl Hosts {
    /// `named` is what `--host` was given, and `bound` the address that came to.
    pub fn of(named: &str, bound: IpAddr) -> Self {
        let mut names = vec![plain(named)];
        let mut addresses = vec![bound];
        if bound.is_loopback() || bound.is_unspecified() {
            names.push("localhost".to_owned());
            addresses.push(Ipv4Addr::LOCALHOST.into());
            addresses.push(Ipv6Addr::LOCALHOST.into());
        }
        Self {
            names,
            addresses,
            any_address: bound.is_unspecified(),
        }
    }

    pub fn admits(&self, host: &[u8]) -> bool {
        let Some(name) = std::str::from_utf8(host)
            .ok()
            .and_then(|one| without_port(one.trim()))
            .map(plain)
        else {
            return false;
        };
        match name.parse::<IpAddr>() {
            Ok(address) => self.any_address || self.addresses.contains(&address),
            Err(_) => self.names.contains(&name),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Hosts;

    fn admits(named: &str, bound: &str, host: &str) -> bool {
        Hosts::of(named, bound.parse().unwrap()).admits(host.as_bytes())
    }

    #[test]
    fn a_loopback_server_answers_to_this_machines_names() {
        for host in [
            "127.0.0.1:4321",
            "127.0.0.1",
            "localhost:4321",
            "LOCALHOST.:8080",
            "[::1]:4321",
            "[0:0:0:0:0:0:0:1]",
        ] {
            assert!(admits("127.0.0.1", "127.0.0.1", host), "{host}");
        }
        for host in [
            "evil.example",
            "evil.example:4321",
            "localhost.evil.example",
            "localhost@evil.example",
            "localhost:x",
            "192.168.1.5:4321",
            "",
            ":4321",
            "[::1",
            "[::1]x",
        ] {
            assert!(!admits("127.0.0.1", "127.0.0.1", host), "{host}");
        }
        assert!(!Hosts::of("127.0.0.1", "127.0.0.1".parse().unwrap()).admits(b"\xff"));
    }

    #[test]
    fn a_server_started_for_a_name_answers_to_it() {
        assert!(admits("box.local", "192.168.1.5", "box.local:4321"));
        assert!(admits("box.local", "192.168.1.5", "192.168.1.5"));
        assert!(!admits("box.local", "192.168.1.5", "localhost"));
        assert!(!admits("box.local", "192.168.1.5", "other.local"));
    }

    #[test]
    fn a_server_on_every_address_answers_to_any_address_and_no_strange_name() {
        for bound in ["0.0.0.0", "::"] {
            assert!(admits(bound, bound, "192.168.1.5:4321"));
            assert!(admits(bound, bound, "[fe80::1]:4321"));
            assert!(admits(bound, bound, "localhost:4321"));
            assert!(!admits(bound, bound, "evil.example"));
        }
    }
}
