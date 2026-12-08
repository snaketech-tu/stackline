//! Providers: the ways Stackline reaches a Docker Engine API.
//!
//! Each connection names one provider and its settings ([`ProviderConfig`]).
//! A provider checks those settings ([`Provider::validate`]) and opens a
//! [`Session`], which hands out the [`Endpoint`] that [`crate::docker::DockerClient`]s
//! talk to and owns whatever keeps it working (an ssh process, say).
//!
//! Adding a provider, Tailscale for example, takes three things: a settings
//! type, an implementation of [`Provider`] for it, and a variant in
//! [`ProviderConfig`] and [`ProviderKind`]. Every `match` that has to know
//! about it fails to compile until it does.
//!
//! Settings come from the API and from a config file people may edit by hand,
//! and some of them end up on a command line. So [`ProviderConfig::open`]
//! validates again before anything runs, whoever checked them before.

pub mod local;
pub mod ssh;

use std::fmt;
use std::future::Future;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::docker::Endpoint;

pub use local::LocalConfig;
pub use ssh::SshConfig;

/// A way of reaching Docker, with its settings as the type implementing it.
pub trait Provider {
    /// The provider these settings belong to.
    const KIND: ProviderKind;

    /// Refuses settings that are malformed or could be read as something else
    /// (a host name that is really a command-line option, say).
    fn validate(&self) -> Result<(), Invalid>;

    /// What opening it does, for the connection test, e.g. "SSH to deploy@host and reach /var/run/docker.sock".
    fn open_step(&self) -> String;

    /// Connects. Only called with settings that passed [`Provider::validate`].
    fn open(&self) -> impl Future<Output = Result<Box<dyn Session>>> + Send;
}

/// An opened provider: where Docker is reached now, and what keeps it reachable.
/// Dropping it closes it.
pub trait Session: Send {
    /// Where Docker requests go.
    fn endpoint(&self) -> Endpoint;

    /// Where it connects, for people: `ssh deploy@host:2222`, `npipe:////./pipe/docker_engine`.
    fn label(&self) -> String;

    /// Whether the session still works. A dead one is opened again.
    fn is_alive(&mut self) -> bool {
        true
    }

    /// Why this way of reaching Docker is less safe than it should be, if it is.
    fn warning(&self) -> Option<&str> {
        None
    }

    /// The last thing the transport said about a problem (ssh's stderr, say).
    fn last_message(&self) -> Option<String> {
        None
    }

    /// Stops it right away, e.g. before Stackline exits.
    fn close(&mut self) {}
}

/// The providers Stackline knows, as stored in a connection's `kind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderKind {
    /// Docker on this computer.
    Local,
    /// Docker on a server, through the system's `ssh`.
    Ssh,
}

impl ProviderKind {
    /// The stored `kind`, also used to say which transport printed a message.
    pub fn name(self) -> &'static str {
        match self {
            ProviderKind::Local => "local",
            ProviderKind::Ssh => "ssh",
        }
    }
}

/// A connection's provider and its settings. Stored flattened into the
/// connection: `{"kind": "ssh", "target": "deploy@host", …}`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ProviderConfig {
    Local(LocalConfig),
    Ssh(SshConfig),
}

impl Default for ProviderConfig {
    fn default() -> Self {
        ProviderConfig::Local(LocalConfig::default())
    }
}

/// Runs `$body` with `$p` bound to the settings of whichever provider `$cfg` holds.
macro_rules! with_provider {
    ($cfg:expr, $p:ident => $body:expr) => {
        match $cfg {
            ProviderConfig::Local($p) => $body,
            ProviderConfig::Ssh($p) => $body,
        }
    };
}

impl ProviderConfig {
    pub fn kind(&self) -> ProviderKind {
        fn of<P: Provider>(_: &P) -> ProviderKind {
            P::KIND
        }
        with_provider!(self, p => of(p))
    }

    pub fn validate(&self) -> Result<(), Invalid> {
        with_provider!(self, p => p.validate())
    }

    pub fn open_step(&self) -> String {
        with_provider!(self, p => p.open_step())
    }

    /// Validates the settings, then connects.
    pub async fn open(&self) -> Result<Box<dyn Session>> {
        self.validate()?;
        with_provider!(self, p => p.open().await)
    }
}

/// A setting a provider refuses, and which field it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invalid {
    /// The field as the API and config file name it, e.g. `target`.
    pub field: &'static str,
    /// What is wrong, in words for people.
    pub message: String,
}

impl Invalid {
    pub fn new(field: &'static str, message: impl Into<String>) -> Invalid {
        Invalid { field, message: message.into() }
    }
}

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Invalid {}

/// Checks shared by settings that end up as one argument of a program:
/// not empty, no control characters, no whitespace and nothing that starts
/// like an option (`-oProxyCommand=…`).
pub(crate) fn argument(field: &'static str, value: &str, what: &str) -> Result<(), Invalid> {
    if value.is_empty() {
        return Err(Invalid::new(field, format!("Enter {what}.")));
    }
    if value.starts_with('-') {
        return Err(Invalid::new(field, format!("{what} cannot start with \"-\".")));
    }
    if value.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(Invalid::new(field, format!("{what} cannot contain spaces or control characters.")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_names_are_the_stored_kinds() {
        for cfg in [ProviderConfig::default(), ProviderConfig::Ssh(SshConfig::default())] {
            let stored = serde_json::to_value(&cfg).unwrap();
            assert_eq!(stored["kind"], cfg.kind().name());
        }
    }

    #[test]
    fn connections_keep_their_stored_shape() {
        let ssh: ProviderConfig = serde_json::from_str(r#"{"kind":"ssh","target":"deploy@203.0.113.10","port":2222}"#).unwrap();
        assert_eq!(ssh.kind(), ProviderKind::Ssh);
        let ProviderConfig::Ssh(s) = &ssh else { panic!() };
        assert_eq!((s.target.as_str(), s.port, s.socket.as_str()), ("deploy@203.0.113.10", Some(2222), "/var/run/docker.sock"));
        let local: ProviderConfig = serde_json::from_str(r#"{"kind":"local"}"#).unwrap();
        assert_eq!(local, ProviderConfig::default());
        assert_eq!(serde_json::to_string(&local).unwrap(), r#"{"kind":"local"}"#);
        // A provider this version does not know is an error, not a silent local connection.
        assert!(serde_json::from_str::<ProviderConfig>(r#"{"kind":"tailscale","target":"x"}"#).is_err());
    }

    #[test]
    fn arguments_cannot_pass_for_options() {
        for bad in ["", "-oProxyCommand=calc", "--", "a b", "a\tb", "a\nb", "host\u{0}"] {
            assert!(argument("target", bad, "a host").is_err(), "{bad:?} must be refused");
        }
        assert!(argument("target", "deploy@host-1.example", "a host").is_ok());
    }

    #[tokio::test]
    async fn opening_validates_whoever_wrote_the_settings() {
        // As if edited into the config file by hand: refused before ssh runs.
        let cfg = ProviderConfig::Ssh(SshConfig { target: "-oProxyCommand=calc".into(), ..SshConfig::default() });
        let err = cfg.open().await.err().expect("refused");
        assert!(err.downcast_ref::<Invalid>().is_some_and(|i| i.field == "target"), "{err:#}");
    }
}
