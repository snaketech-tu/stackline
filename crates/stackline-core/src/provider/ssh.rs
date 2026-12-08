//! The SSH provider: Docker on a server, reached through the system's `ssh`.
//!
//! Stackline runs your system `ssh` so that `~/.ssh/config`, the agent, keys and
//! ProxyJump all work exactly as in a terminal. Nothing is installed or opened
//! on the server.
//!
//! Whoever can reach the local end of a forward controls the server's Docker,
//! so Stackline never opens one that other programs could use:
//!
//! - On macOS and Linux one SSH connection forwards the remote Docker socket
//!   to a socket file in a folder only this user can open.
//! - On Windows, whose OpenSSH cannot listen on socket files, each Docker
//!   connection is an `ssh … docker system dial-stdio` process that speaks
//!   the API over its stdin and stdout. Nothing listens on this computer.
//!   Only a server without `dial-stdio` is reached through a loopback port,
//!   with a warning.
//!
//! Every `ssh` is ended with Stackline, see [`super::process`].

use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use tokio::process::{Child, Command};

use super::{Invalid, Provider, ProviderKind, Session, argument};
use crate::docker::process::{ProcessGroup, StderrTail, background};
use crate::docker::{CommandEndpoint, DockerClient, Endpoint};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SshConfig {
    /// `host`, `user@host` or an alias from `~/.ssh/config`.
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// A specific private key; otherwise ssh picks keys and the agent as usual.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
    /// ProxyJump host, e.g. `me@bastion:22`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jump: Option<String>,
    /// Docker socket path on the remote host.
    #[serde(default = "default_socket")]
    pub socket: String,
}

pub fn default_socket() -> String {
    "/var/run/docker.sock".to_string()
}

impl Default for SshConfig {
    fn default() -> Self {
        SshConfig { target: String::new(), port: None, identity: None, jump: None, socket: default_socket() }
    }
}

impl SshConfig {
    /// `deploy@host:2222`, as people see the connection.
    fn shown(&self) -> String {
        format!("{}{}", self.target, self.port.map(|p| format!(":{p}")).unwrap_or_default())
    }
}

/// Characters of a path on a POSIX server such as `/run/user/1000/docker.sock`.
fn is_path_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "/._-".contains(c)
}

/// Characters of a host, `user@host`, an ssh config alias or an IPv6 address.
fn is_host_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "._-@:[]%+".contains(c)
}

impl Provider for SshConfig {
    const KIND: ProviderKind = ProviderKind::Ssh;

    /// Every value here becomes an argument of `ssh`, and the socket a word of
    /// a command the server's shell runs, so each is held to what it can be.
    fn validate(&self) -> Result<(), Invalid> {
        argument("target", &self.target, "A host, user@host or ssh alias")?;
        if !self.target.chars().all(is_host_char) {
            return Err(Invalid::new("target", format!("\"{}\" is not a host, user@host or ssh alias.", self.target)));
        }
        if self.port == Some(0) {
            return Err(Invalid::new("port", "The port must be between 1 and 65535."));
        }
        if let Some(jump) = self.jump.as_deref().filter(|j| !j.is_empty()) {
            // ssh opens every hop of the list with its own command line, so each must be a host.
            for hop in jump.split(',') {
                argument("jump", hop, "A jump host")?;
                if !hop.chars().all(is_host_char) {
                    return Err(Invalid::new("jump", format!("\"{jump}\" is not a jump host such as me@bastion:22.")));
                }
            }
        }
        if let Some(identity) = self.identity.as_deref().filter(|i| !i.is_empty()) {
            // Paths may hold spaces (C:\Users\Jane Doe\.ssh\id_ed25519); they are one argument either way.
            if identity.starts_with('-') || identity.chars().any(char::is_control) {
                return Err(Invalid::new("identity", "The key file must be a path, and cannot start with \"-\"."));
            }
        }
        // Quoted for the remote shell, but also the right half of `-L local:remote`, where a
        // colon would start another field: so only the characters socket paths are made of.
        if !self.socket.starts_with('/') || !self.socket.chars().all(is_path_char) {
            return Err(Invalid::new("socket", "The Docker socket path must start with / and use only letters, digits and / . _ -."));
        }
        Ok(())
    }

    fn open_step(&self) -> String {
        format!("SSH to {} and reach {}", self.target, self.socket)
    }

    async fn open(&self) -> Result<Box<dyn Session>> {
        Ok(Box::new(SshTunnel::open(self).await?))
    }
}

/// How long ssh may take to log in and reach Docker.
const OPEN_TIMEOUT: Duration = Duration::from_secs(30);

/// Shown when a Windows connection has to fall back to a loopback port.
pub const PORT_WARNING: &str = "This server has no `docker system dial-stdio`, so Stackline forwards its Docker socket to a port on \
                                this computer. While Stackline runs, other programs here can use the server's Docker through it. \
                                Install the Docker CLI on the server to avoid this.";

/// How Stackline reaches Docker over SSH.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    /// One ssh connection with a local forward (`ssh -N -L`).
    Forward,
    /// One `ssh … docker system dial-stdio` per Docker connection.
    Stdio,
}

impl Transport {
    /// Stdio on Windows, a forward to a private socket file elsewhere.
    /// `STACKLINE_SSH_TRANSPORT=stdio` or `forward` picks one.
    pub fn preferred() -> Transport {
        match crate::config::env_var("SSH_TRANSPORT").as_deref() {
            Some("stdio") => Transport::Stdio,
            Some("forward") => Transport::Forward,
            _ if cfg!(windows) => Transport::Stdio,
            _ => Transport::Forward,
        }
    }
}

/// An opened SSH connection to the server's Docker.
pub struct SshTunnel {
    link: Link,
    /// `deploy@host:2222`.
    shown: String,
    /// Set when the link is less safe than it should be.
    warning: Option<&'static str>,
}

enum Link {
    Forward(Forward),
    Stdio(Arc<CommandEndpoint>),
}

impl SshTunnel {
    async fn open(t: &SshConfig) -> Result<SshTunnel> {
        let shown = t.shown();
        if Transport::preferred() == Transport::Stdio {
            match open_stdio(t).await {
                Ok(endpoint) => return Ok(SshTunnel { link: Link::Stdio(endpoint), shown, warning: None }),
                Err(Opened::Unsupported(why)) => tracing::info!("{}: no dial-stdio ({why}), forwarding a port instead", t.target),
                Err(Opened::Failed(e)) => return Err(e),
            }
            let forward = Forward::open(t).await?;
            return Ok(SshTunnel { link: Link::Forward(forward), shown, warning: cfg!(not(unix)).then_some(PORT_WARNING) });
        }
        Ok(SshTunnel { link: Link::Forward(Forward::open(t).await?), shown, warning: None })
    }

    pub fn transport(&self) -> Transport {
        match self.link {
            Link::Forward(_) => Transport::Forward,
            Link::Stdio(_) => Transport::Stdio,
        }
    }
}

impl Session for SshTunnel {
    fn endpoint(&self) -> Endpoint {
        match &self.link {
            Link::Forward(f) => f.local.endpoint(),
            Link::Stdio(c) => Endpoint::Command(c.clone()),
        }
    }

    fn label(&self) -> String {
        format!("ssh {}", self.shown)
    }

    fn is_alive(&mut self) -> bool {
        match &self.link {
            Link::Forward(f) => matches!(f.child.lock().unwrap().try_wait(), Ok(None)),
            // Each request starts its own process; a failed one is reported by the request.
            Link::Stdio(_) => true,
        }
    }

    fn warning(&self) -> Option<&str> {
        self.warning
    }

    /// The last thing ssh printed, e.g. a permission error on the remote socket.
    fn last_message(&self) -> Option<String> {
        match &self.link {
            Link::Forward(f) => f.stderr.last(),
            Link::Stdio(c) => c.stderr().last(),
        }
    }

    fn close(&mut self) {
        match &self.link {
            Link::Forward(f) => f.kill(),
            Link::Stdio(c) => c.kill_all(),
        }
    }
}

impl Drop for SshTunnel {
    fn drop(&mut self) {
        self.close();
    }
}

/// Options every ssh started by Stackline gets, before the target.
fn base_args(t: &SshConfig) -> Vec<String> {
    let mut args: Vec<String> =
        ["-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=15", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=3"]
            .map(String::from)
            .to_vec();
    if let Some(p) = t.port {
        args.extend(["-p".into(), p.to_string()]);
    }
    if let Some(i) = t.identity.as_deref().filter(|s| !s.is_empty()) {
        args.extend(["-i".into(), expand_tilde(i)]);
    }
    if let Some(j) = t.jump.as_deref().filter(|s| !s.is_empty()) {
        args.extend(["-J".into(), j.to_string()]);
    }
    args
}

/// The arguments of `ssh … docker system dial-stdio` for `t`.
fn stdio_args(t: &SshConfig) -> Vec<String> {
    let mut args = base_args(t);
    // -- ends the options: whatever the destination says, ssh reads it as a host.
    args.push("--".into());
    args.push(t.target.clone());
    // The remote shell runs this, so the socket path is quoted.
    args.push(format!("docker --host {} system dial-stdio", shell_quote(&format!("unix://{}", t.socket))));
    args
}

/// Quotes a word for a POSIX shell.
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Why opening a stdio link failed.
enum Opened {
    /// The server cannot do it; a forward may still work.
    Unsupported(String),
    Failed(anyhow::Error),
}

async fn open_stdio(t: &SshConfig) -> Result<Arc<CommandEndpoint>, Opened> {
    let label = format!("ssh {}{}", t.target, t.port.map(|p| format!(":{p}")).unwrap_or_default());
    let endpoint = CommandEndpoint::new(ssh_binary(), stdio_args(t), label);
    let probe = DockerClient::new(Endpoint::Command(endpoint.clone()));
    let result = tokio::time::timeout(OPEN_TIMEOUT, probe.ping()).await;
    match result {
        Ok(Ok(())) => Ok(endpoint),
        Ok(Err(e)) => {
            // ssh's last words arrive on another pipe, a moment after the request fails.
            tokio::time::sleep(Duration::from_millis(150)).await;
            let said = endpoint.stderr().text();
            endpoint.kill_all();
            if dial_stdio_missing(&said) {
                return Err(Opened::Unsupported(said));
            }
            let last = endpoint.stderr().last().map(|m| format!(": {m}")).unwrap_or_default();
            Err(Opened::Failed(e.context(format!("ssh to {} failed{last}", t.target))))
        }
        Err(_) => {
            endpoint.kill_all();
            Err(Opened::Failed(anyhow::anyhow!("ssh to {} did not reach Docker within {OPEN_TIMEOUT:?}", t.target)))
        }
    }
}

/// Whether the server lacks what `docker system dial-stdio` needs.
fn dial_stdio_missing(stderr: &str) -> bool {
    let s = stderr.to_lowercase();
    ["command not found", "not a docker command", "unknown command", "unknown flag", "no such file or directory: docker"]
        .iter()
        .any(|m| s.contains(m))
        || (s.contains("docker") && s.contains("not found"))
}

/// `ssh -N -L <local>:<remote socket>`: one connection that forwards the socket.
struct Forward {
    child: Arc<Mutex<Child>>,
    local: Local,
    stderr: StderrTail,
    processes: ProcessGroup,
}

impl Forward {
    async fn open(t: &SshConfig) -> Result<Forward> {
        let local = Local::new()?;
        let mut cmd = Command::new(ssh_binary());
        cmd.args(base_args(t)).args(["-N", "-o", "ExitOnForwardFailure=yes"]);
        #[cfg(unix)]
        // Replace a stale socket file, and keep the new one to this user.
        cmd.args(["-o", "StreamLocalBindUnlink=yes", "-o", "StreamLocalBindMask=0177"]);
        cmd.arg("-L").arg(format!("{}:{}", local.listen_spec(), t.socket));
        cmd.arg("--").arg(&t.target);
        let mut cmd = background(cmd);
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        let mut child = cmd.spawn().context("could not start `ssh`. Is the OpenSSH client installed and on PATH?")?;
        let stderr = StderrTail::default();
        stderr.follow(&mut child);
        let processes = ProcessGroup::default();
        let forward = Forward { child: processes.adopt(child), local, stderr, processes };

        let started = Instant::now();
        loop {
            let exited = forward.child.lock().unwrap().try_wait()?;
            if let Some(status) = exited {
                tokio::time::sleep(Duration::from_millis(100)).await;
                let msg = forward.stderr.text();
                bail!("ssh to {} exited ({status}){}", t.target, if msg.is_empty() { String::new() } else { format!(": {msg}") });
            }
            if forward.local.endpoint().connect().await.is_ok() {
                return Ok(forward);
            }
            if started.elapsed() > OPEN_TIMEOUT {
                bail!("ssh to {} did not come up within {OPEN_TIMEOUT:?}", t.target);
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    }

    fn kill(&self) {
        self.processes.kill_all();
        #[cfg(unix)]
        {
            let Local::Socket(dir) = &self.local;
            let _ = std::fs::remove_dir_all(&dir.0);
        }
    }
}

/// The local end of the forward.
enum Local {
    /// A socket file in a private folder, removed with the tunnel.
    #[cfg(unix)]
    Socket(PrivateDir),
    /// A loopback port, only when the server cannot do `dial-stdio`.
    #[cfg(not(unix))]
    Port(String),
}

impl Local {
    fn new() -> Result<Local> {
        #[cfg(unix)]
        {
            Ok(Local::Socket(PrivateDir::new()?))
        }
        #[cfg(not(unix))]
        {
            Ok(Local::Port(format!("127.0.0.1:{}", free_port()?)))
        }
    }

    /// What `ssh -L` listens on.
    fn listen_spec(&self) -> String {
        match self {
            #[cfg(unix)]
            Local::Socket(d) => d.socket().display().to_string(),
            #[cfg(not(unix))]
            Local::Port(a) => a.clone(),
        }
    }

    fn endpoint(&self) -> Endpoint {
        match self {
            #[cfg(unix)]
            Local::Socket(d) => Endpoint::Unix(d.socket()),
            #[cfg(not(unix))]
            Local::Port(a) => Endpoint::Tcp(a.clone()),
        }
    }
}

/// A folder only this user can open, holding the tunnel's socket. Removed
/// when the tunnel goes away.
#[cfg(unix)]
struct PrivateDir(std::path::PathBuf);

#[cfg(unix)]
impl PrivateDir {
    fn new() -> Result<PrivateDir> {
        use std::os::unix::fs::DirBuilderExt;
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        // The runtime folder is private already; the temporary folder is shared,
        // so the new folder must not exist yet (no one can have prepared it).
        let base = dirs::runtime_dir().filter(|d| d.is_dir()).unwrap_or_else(std::env::temp_dir);
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
        for _ in 0..20 {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = base.join(format!("stackline-{}-{nanos:x}-{n}", std::process::id()));
            match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
                Ok(()) => {
                    let d = PrivateDir(dir);
                    // A socket path longer than about 100 bytes cannot be bound (macOS: 104).
                    let len = d.socket().as_os_str().len();
                    if len > 100 {
                        bail!("the folder for the SSH socket has too long a path ({len} bytes): {}", d.0.display());
                    }
                    return Ok(d);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e).with_context(|| format!("could not create a folder in {}", base.display())),
            }
        }
        bail!("could not create a private folder in {}", base.display())
    }

    fn socket(&self) -> std::path::PathBuf {
        self.0.join("docker.sock")
    }
}

#[cfg(unix)]
impl Drop for PrivateDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(not(unix))]
fn free_port() -> Result<u16> {
    let l = std::net::TcpListener::bind("127.0.0.1:0")?;
    Ok(l.local_addr()?.port())
}

/// The ssh client to run: `STACKLINE_SSH` (or `SWARMDASH_SSH`) if set, otherwise `ssh` from PATH.
fn ssh_binary() -> String {
    crate::config::env_var("SSH").filter(|s| !s.is_empty()).unwrap_or_else(|| "ssh".to_string())
}

fn expand_tilde(p: &str) -> String {
    if let Some(rest) = p.strip_prefix("~/").or_else(|| p.strip_prefix("~\\"))
        && let Some(home) = dirs::home_dir()
    {
        return home.join(rest).display().to_string();
    }
    p.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(socket: &str) -> SshConfig {
        SshConfig {
            target: "deploy@example".into(),
            port: Some(2222),
            identity: None,
            jump: Some("me@bastion".into()),
            socket: socket.into(),
        }
    }

    #[test]
    fn the_stdio_link_runs_dial_stdio_on_the_configured_socket() {
        let args = stdio_args(&target("/run/user/1000/docker.sock"));
        let at = |a: &str| args.iter().position(|x| x == a).unwrap_or_else(|| panic!("{a} missing in {args:?}"));
        assert!(at("BatchMode=yes") > 0);
        assert_eq!(args[at("-p") + 1], "2222");
        assert_eq!(args[at("-J") + 1], "me@bastion");
        assert!(at("deploy@example") < args.len() - 1, "the target comes before the remote command");
        assert_eq!(at("--") + 1, at("deploy@example"), "options end right before the target");
        assert_eq!(args.last().unwrap(), "docker --host 'unix:///run/user/1000/docker.sock' system dial-stdio");
        assert!(!args.iter().any(|a| a == "-L" || a == "-N"), "nothing listens locally: {args:?}");
    }

    #[test]
    fn socket_paths_cannot_break_out_of_the_remote_command() {
        let args = stdio_args(&target("/tmp/x';reboot;'"));
        assert_eq!(args.last().unwrap(), r"docker --host 'unix:///tmp/x'\'';reboot;'\''' system dial-stdio");
    }

    #[test]
    fn settings_that_could_run_commands_are_refused() {
        let with = |f: fn(&mut SshConfig)| {
            let mut c = target("/var/run/docker.sock");
            f(&mut c);
            c.validate().err().map(|e| e.field)
        };
        assert_eq!(with(|_| {}), None);
        // ssh would read these as options; -oProxyCommand runs a program on this computer.
        assert_eq!(with(|c| c.target = "-oProxyCommand=calc.exe".into()), Some("target"));
        assert_eq!(with(|c| c.target = "host -oProxyCommand=calc".into()), Some("target"));
        assert_eq!(with(|c| c.target = "host;calc".into()), Some("target"));
        assert_eq!(with(|c| c.target = "$(calc)".into()), Some("target"));
        assert_eq!(with(|c| c.target = String::new()), Some("target"));
        assert_eq!(with(|c| c.jump = Some("-oProxyCommand=calc".into())), Some("jump"));
        assert_eq!(with(|c| c.jump = Some("a b".into())), Some("jump"));
        assert_eq!(with(|c| c.jump = Some("bastion,-oProxyCommand=calc".into())), Some("jump"));
        assert_eq!(with(|c| c.jump = Some("bastion,".into())), Some("jump"));
        assert_eq!(with(|c| c.identity = Some("-oProxyCommand=calc".into())), Some("identity"));
        assert_eq!(with(|c| c.identity = Some("key\nProxyCommand calc".into())), Some("identity"));
        assert_eq!(with(|c| c.port = Some(0)), Some("port"));
        assert_eq!(with(|c| c.socket = "docker.sock".into()), Some("socket"));
        assert_eq!(with(|c| c.socket = "/x\ncalc".into()), Some("socket"));
        assert_eq!(with(|c| c.socket = "/x';reboot;'".into()), Some("socket"));
        assert_eq!(with(|c| c.socket = "/x:127.0.0.1:22".into()), Some("socket"));
        assert_eq!(with(|c| c.socket = "/run/user/1000/docker.sock".into()), None);
        // What people really type.
        assert_eq!(with(|c| c.target = "[2001:db8::1]".into()), None);
        assert_eq!(with(|c| c.jump = Some("me@bastion:22,me@inner".into())), None);
        assert_eq!(with(|c| c.identity = Some(r"C:\Users\Jane Doe\.ssh\id_ed25519".into())), None);
    }

    #[test]
    fn a_server_without_dial_stdio_is_told_apart_from_a_failed_login() {
        assert!(dial_stdio_missing("bash: line 1: docker: command not found"));
        assert!(dial_stdio_missing("docker: 'system dial-stdio' is not a docker command."));
        assert!(dial_stdio_missing("sh: 1: docker: not found"));
        assert!(!dial_stdio_missing("deploy@example: Permission denied (publickey)."));
        assert!(!dial_stdio_missing("ssh: Could not resolve hostname example: Name or service not known"));
        assert!(!dial_stdio_missing("permission denied while trying to connect to the Docker daemon socket"));
    }

    /// A Python stand-in for Docker on stdin and stdout, as `docker system
    /// dial-stdio` is: answers HTTP/1.1 requests with keep-alive until stdin closes.
    const FAKE_DIAL_STDIO: &str = r#"
import sys
inp, out = sys.stdin.buffer, sys.stdout.buffer
while True:
    head = b""
    while not head.endswith(b"\r\n\r\n"):
        c = inp.read(1)
        if not c:
            sys.exit(0)
        head += c
    path = head.split(b" ")[1]
    body = b'{"Version":"fake","Path":"' + path + b'"}'
    out.write(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: %d\r\n\r\n%s" % (len(body), body))
    out.flush()
"#;

    fn python() -> Option<&'static str> {
        ["python3", "python"]
            .into_iter()
            .find(|p| std::process::Command::new(p).arg("--version").output().is_ok_and(|o| o.status.success()))
    }

    #[tokio::test]
    async fn a_command_endpoint_carries_docker_requests_and_reuses_its_process() {
        let Some(py) = python() else {
            eprintln!("skipped: no Python to stand in for dial-stdio");
            return;
        };
        let endpoint = CommandEndpoint::new(py, vec!["-u".into(), "-c".into(), FAKE_DIAL_STDIO.into()], "fake");
        let client = DockerClient::new(Endpoint::Command(endpoint.clone()));
        for path in ["/version", "/info", "/containers/json"] {
            let v: serde_json::Value = client.get_json(path).await.unwrap();
            assert_eq!(v["Path"], path);
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        assert_eq!(endpoint.processes(), 1, "requests one after another share one process");

        endpoint.kill_all();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(endpoint.processes(), 0, "every process ends with its connection");
    }

    #[cfg(unix)]
    mod forward {
        use super::super::*;

        /// Stands in for `ssh`: serves the `-L` socket and answers every request
        /// like Docker's `/version`, and writes down the arguments it got.
        const FAKE_SSH: &str = r#"#!/usr/bin/env python3
import os, socket, sys
args = sys.argv[1:]
open(os.environ["FAKE_SSH_ARGS"], "w").write("\n".join(args))
local = args[args.index("-L") + 1].rsplit(":", 1)[0]
s = socket.socket(socket.AF_UNIX)
s.bind(local)
s.listen(8)
while True:
    c, _ = s.accept()
    data = b""
    while b"\r\n\r\n" not in data:
        chunk = c.recv(4096)
        if not chunk:
            break
        data += chunk
    body = b'{"Version":"fake"}'
    try:
        if data:
            c.sendall(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: %d\r\nConnection: close\r\n\r\n%s" % (len(body), body))
    except OSError:
        pass
    c.close()
"#;

        #[tokio::test]
        async fn the_tunnel_is_a_private_socket_not_a_port() {
            use std::os::unix::fs::PermissionsExt;
            let dir = std::env::temp_dir().join(format!("stackline-fake-ssh-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let ssh = dir.join("ssh");
            std::fs::write(&ssh, FAKE_SSH).unwrap();
            std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
            let args_file = dir.join("args");
            // Only this test runs ssh, so changing the environment is safe here.
            unsafe {
                std::env::set_var("STACKLINE_SSH", &ssh);
                std::env::set_var("FAKE_SSH_ARGS", &args_file);
            }
            let target = SshConfig { target: "me@example".into(), port: None, identity: None, jump: None, socket: default_socket() };
            let mut tunnel = SshTunnel::open(&target).await.unwrap();
            assert_eq!(tunnel.transport(), Transport::Forward);
            assert!(tunnel.warning().is_none());

            let Endpoint::Unix(sock) = tunnel.endpoint() else { panic!("an SSH tunnel must not listen on a TCP port") };
            let folder = sock.parent().unwrap().to_path_buf();
            assert_eq!(std::fs::metadata(&folder).unwrap().permissions().mode() & 0o777, 0o700);
            let args = std::fs::read_to_string(&args_file).unwrap();
            assert!(args.contains(&format!("{}:/var/run/docker.sock", sock.display())), "{args}");
            assert!(args.contains("StreamLocalBindMask=0177") && args.contains("BatchMode=yes"), "{args}");

            let v: serde_json::Value = DockerClient::new(tunnel.endpoint()).get_json("/version").await.unwrap();
            assert_eq!(v["Version"], "fake");

            tunnel.close();
            drop(tunnel);
            assert!(!folder.exists(), "the socket folder is removed with the tunnel");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
