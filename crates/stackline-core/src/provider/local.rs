//! Docker on this computer: its socket or named pipe, or an address given by hand.

use std::net::IpAddr;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::{Invalid, Provider, ProviderKind, Session};
use crate::docker::Endpoint;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LocalConfig {
    /// Overrides the platform default, e.g. `unix:///run/user/1000/docker.sock`
    /// or `npipe:////./pipe/docker_engine`. Empty means the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
}

/// Shown when Docker is reached over plain TCP on another machine.
pub const PLAIN_TCP_WARNING: &str = "Docker is reached over plain TCP on another machine: anyone on the way can read and change it, \
                                     and there is no password. Use an SSH connection instead.";

impl LocalConfig {
    /// The endpoint these settings point at. Errors name the problem.
    fn resolve(&self) -> Result<Endpoint, Invalid> {
        let raw = self.endpoint.as_deref().unwrap_or_default();
        // Checked before trimming, so a pasted newline is refused, not quietly dropped.
        if raw.chars().any(char::is_control) {
            return Err(Invalid::new("endpoint", "The Docker address cannot contain control characters."));
        }
        let text = raw.trim();
        if text.is_empty() {
            return Ok(Endpoint::local_default());
        }
        let endpoint = Endpoint::parse(text).ok_or_else(|| {
            Invalid::new("endpoint", format!("\"{text}\" is not a Docker address. Use unix://…, npipe://… or tcp://host:port."))
        })?;
        match &endpoint {
            Endpoint::Tcp(addr) => {
                tcp_host(addr)
                    .ok_or_else(|| Invalid::new("endpoint", format!("\"{addr}\" needs a host and a port, e.g. tcp://127.0.0.1:2375.")))?;
            }
            Endpoint::Unix(path) if !path.is_absolute() && !path.starts_with("/") => {
                return Err(Invalid::new("endpoint", "The socket path must start with /."));
            }
            _ => {}
        }
        Ok(endpoint)
    }
}

/// The host of a `host:port` address, or None when it is not one.
fn tcp_host(addr: &str) -> Option<&str> {
    let (host, port) = addr.rsplit_once(':')?;
    let host = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host);
    let is_host = !host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || ".-_:%".contains(c));
    (is_host && port.parse::<u16>().is_ok_and(|p| p > 0)).then_some(host)
}

/// Whether Docker at this address is on this computer.
fn on_this_computer(endpoint: &Endpoint) -> bool {
    match endpoint {
        Endpoint::Tcp(addr) => {
            tcp_host(addr).is_some_and(|h| h.eq_ignore_ascii_case("localhost") || h.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback()))
        }
        _ => true,
    }
}

impl Provider for LocalConfig {
    const KIND: ProviderKind = ProviderKind::Local;

    fn validate(&self) -> Result<(), Invalid> {
        self.resolve().map(drop)
    }

    fn open_step(&self) -> String {
        "Open the local Docker socket".to_string()
    }

    async fn open(&self) -> Result<Box<dyn Session>> {
        let endpoint = self.resolve()?;
        let warning = (!on_this_computer(&endpoint)).then_some(PLAIN_TCP_WARNING);
        Ok(Box::new(LocalSession { endpoint, warning }))
    }
}

/// Nothing to keep alive: every request opens the socket or pipe itself.
struct LocalSession {
    endpoint: Endpoint,
    warning: Option<&'static str>,
}

impl Session for LocalSession {
    fn endpoint(&self) -> Endpoint {
        self.endpoint.clone()
    }

    fn label(&self) -> String {
        self.endpoint.describe()
    }

    fn warning(&self) -> Option<&str> {
        self.warning
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(endpoint: &str) -> LocalConfig {
        LocalConfig { endpoint: Some(endpoint.into()) }
    }

    #[test]
    fn the_default_and_docker_host_style_addresses_are_accepted() {
        assert!(LocalConfig::default().validate().is_ok());
        assert!(at("  ").validate().is_ok(), "blank means the default");
        for ok in ["unix:///var/run/docker.sock", "npipe:////./pipe/docker_engine", "tcp://127.0.0.1:2375", "tcp://[::1]:2375"] {
            assert!(at(ok).validate().is_ok(), "{ok}");
        }
    }

    #[test]
    fn malformed_addresses_are_refused_with_the_field() {
        for bad in [
            "ssh://me@host",
            "tcp://nohost",
            "tcp://:2375",
            "tcp://host:0",
            "tcp://host:99999",
            "unix:///var/run/docker.sock\n",
            "docker.sock",
            "tcp://host/x:2375",
            "tcp://a b:2375",
            "tcp://user@host:2375",
        ] {
            let err = at(bad).validate().expect_err(bad);
            assert_eq!(err.field, "endpoint", "{bad}");
        }
    }

    #[tokio::test]
    async fn plain_tcp_to_another_machine_is_flagged() {
        let far = at("tcp://192.0.2.10:2375").open().await.unwrap();
        assert_eq!(far.warning(), Some(PLAIN_TCP_WARNING));
        for near in ["tcp://127.0.0.1:2375", "tcp://localhost:2375", "tcp://[::1]:2375", "unix:///var/run/docker.sock"] {
            assert_eq!(at(near).open().await.unwrap().warning(), None, "{near}");
        }
    }
}
