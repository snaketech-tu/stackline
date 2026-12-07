//! Keeps every opened connection alive: one task refreshes the cluster state,
//! another collects logs. The HTTP API only reads what these tasks produce.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use serde::Serialize;
use tokio::task::JoinHandle;

use crate::alerts::Alerts;
use crate::collector::Collector;
use crate::config::{AppConfig, ConnectionConfig, ConnectionKind, Paths, Settings};
use crate::docker::ssh::SshTunnel;
use crate::docker::{DockerClient, Endpoint};
use crate::events::EventPoller;
use crate::model::Snapshot;
use crate::snapshot::{self, Options};
use crate::store::{HostCheck, Store};

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Connecting,
    Connected,
    Error,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnState {
    pub status: Status,
    pub error: Option<String>,
    pub latency_ms: Option<u64>,
    pub endpoint: Option<String>,
    /// Why the way Docker is reached is less safe than it should be.
    pub warning: Option<String>,
    pub updated_at: Option<i64>,
    pub logs_synced_at: Option<i64>,
    pub log_errors: Vec<String>,
    /// The connection now reaches another host or swarm than its stored
    /// lines come from. Nothing is collected until the user decides whether
    /// the old lines stay ([`crate::store::Store::accept_host`]).
    pub other_host: bool,
}

/// One opened connection.
pub struct Runtime {
    pub cfg: ConnectionConfig,
    snapshot: RwLock<Option<Arc<Snapshot>>>,
    state: RwLock<ConnState>,
    client: tokio::sync::Mutex<Option<(DockerClient, Option<SshTunnel>)>>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
    /// CPU counters per container from the last refresh.
    cpu: Mutex<snapshot::CpuSamples>,
    /// Which stopped containers ran out of memory, so each is inspected once.
    oom: Mutex<snapshot::OomKills>,
}

impl Runtime {
    fn new(cfg: ConnectionConfig) -> Self {
        Self {
            cfg,
            snapshot: RwLock::new(None),
            state: RwLock::new(ConnState {
                status: Status::Connecting,
                error: None,
                latency_ms: None,
                endpoint: None,
                warning: None,
                updated_at: None,
                logs_synced_at: None,
                log_errors: vec![],
                other_host: false,
            }),
            client: tokio::sync::Mutex::new(None),
            tasks: Mutex::new(vec![]),
            cpu: Mutex::default(),
            oom: Mutex::default(),
        }
    }

    pub fn snapshot(&self) -> Option<Arc<Snapshot>> {
        self.snapshot.read().unwrap().clone()
    }

    pub fn state(&self) -> ConnState {
        self.state.read().unwrap().clone()
    }

    /// The host this connection reaches now, as the store remembers hosts.
    pub fn identity(&self) -> Option<String> {
        self.snapshot()?.identity()
    }

    /// The user answered the question about another host: collecting goes on.
    pub fn host_accepted(&self) {
        self.state.write().unwrap().other_host = false;
    }

    /// Reads the full configuration of a service by its full name.
    pub async fn details(&self, name: &str) -> Result<Option<crate::details::ServiceDetails>> {
        let Some(snap) = self.snapshot() else { return Ok(None) };
        let Some((svc, kind)) = snap.stacks.iter().find_map(|st| st.services.iter().find(|s| s.full_name == name).map(|s| (s, st.kind)))
        else {
            return Ok(None);
        };
        let client = self.client().await?;
        Ok(Some(crate::details::fetch(&client, svc, kind).await?))
    }

    /// Makes a change (restart, stop, start, scale). The caller checks that the
    /// connection is not read-only. Returns what was done and the matching command.
    /// Reads the state again right after, so the next look shows the change.
    /// `host` is the server changes were allowed for: nothing is sent unless
    /// the state the plan is made from comes from that server.
    /// Every change is also stored as an event of kind `action`, so it shows
    /// on the time graphs next to what it was meant to fix.
    pub async fn act(
        &self,
        req: &crate::actions::Request,
        host: &str,
        settings: &Settings,
        store: &Arc<Store>,
    ) -> Result<crate::actions::Plan> {
        let snap = self.snapshot().ok_or_else(|| anyhow::anyhow!("Not connected yet."))?;
        if snap.identity().as_deref() != Some(host) {
            anyhow::bail!("{} now reaches another server than changes were allowed for.", self.cfg.name);
        }
        let (svc, kind) = snap
            .stacks
            .iter()
            .filter(|st| req.stack.as_ref().is_none_or(|n| &st.name == n))
            .find_map(|st| st.services.iter().find(|s| s.full_name == req.service).map(|s| (s, st.kind)))
            .ok_or_else(|| anyhow::anyhow!("{} is not running here.", req.service))?;
        let plan = crate::actions::plan(req, svc, kind)?;
        if req.dry {
            return Ok(plan);
        }
        // What runs must be what was shown: a container replaced since then
        // would otherwise be restarted or stopped without anyone seeing it.
        if let Some(expected) = &req.expect
            && *expected != plan.fingerprint()
        {
            return Err(anyhow::Error::new(crate::actions::Changed));
        }
        let client = self.client().await?;
        tracing::info!(connection = %self.cfg.name, command = %plan.command, "changing a service");
        let res = crate::actions::run(&client, &plan).await;
        let ts = chrono::Utc::now().timestamp_micros();
        let outcome = match &res {
            Ok(()) => "done".to_string(),
            Err(e) => format!("failed: {e:#}"),
        };
        let event = crate::events::Event {
            key: format!("action:{ts}:{}", plan.fingerprint()),
            ts,
            stack: svc.stack.clone(),
            service: svc.full_name.clone(),
            replica: req.replica.clone().unwrap_or_default(),
            node: String::new(),
            source: String::new(),
            kind: crate::events::Kind::Action,
            exit_code: None,
            detail: Some(format!("{} · {outcome}", plan.command)),
        };
        let (store, conn) = (store.clone(), self.cfg.id.clone());
        match tokio::task::spawn_blocking(move || store.insert_events(&conn, &[event])).await {
            Ok(Ok(_)) => {}
            Ok(Err(e)) => tracing::warn!("could not store the change made on {}: {e:#}", self.cfg.name),
            Err(_) => {}
        }
        self.refresh(settings).await;
        res.map(|()| plan)
    }

    /// Returns a working client, (re)opening the SSH tunnel when needed.
    async fn client(&self) -> Result<DockerClient> {
        let mut guard = self.client.lock().await;
        if let Some((client, tunnel)) = guard.as_mut()
            && tunnel.as_mut().is_none_or(|t| t.is_alive())
        {
            return Ok(client.clone());
        }
        *guard = None;
        let (client, tunnel) = open(&self.cfg).await?;
        {
            let mut st = self.state.write().unwrap();
            st.endpoint = Some(describe(&self.cfg, client.endpoint()));
            st.warning = tunnel.as_ref().and_then(|t| t.warning()).map(str::to_string);
        }
        *guard = Some((client.clone(), tunnel));
        Ok(client)
    }

    async fn drop_client(&self) -> Option<String> {
        let mut guard = self.client.lock().await;
        let msg = guard.as_ref().and_then(|(_, t)| t.as_ref().and_then(|t| t.last_message()));
        *guard = None;
        msg
    }

    async fn refresh(&self, settings: &Settings) {
        let result = async {
            let client = self.client().await?;
            let started = Instant::now();
            client.ping().await?;
            let ms = started.elapsed().as_millis() as u64;
            Ok::<_, anyhow::Error>((
                snapshot::fetch(&client, &Options { stats: settings.collect_stats, cpu: &self.cpu, oom: &self.oom }).await?,
                ms,
            ))
        }
        .await;
        match result {
            Ok((snap, ms)) => {
                *self.snapshot.write().unwrap() = Some(Arc::new(snap));
                let mut st = self.state.write().unwrap();
                st.status = Status::Connected;
                st.error = None;
                st.latency_ms = Some(ms);
                st.updated_at = Some(chrono::Utc::now().timestamp_millis());
            }
            Err(e) => {
                let hint = self.drop_client().await;
                let mut msg = format!("{e:#}");
                if let Some(h) = hint.filter(|h| !msg.contains(h.as_str())) {
                    msg = format!("{msg} (ssh: {h})");
                }
                let mut st = self.state.write().unwrap();
                st.status = Status::Error;
                st.error = Some(explain(&msg));
            }
        }
    }
}

/// Opens a client for a connection without starting any background work.
pub async fn open(cfg: &ConnectionConfig) -> Result<(DockerClient, Option<SshTunnel>)> {
    match &cfg.kind {
        ConnectionKind::Local { endpoint } => {
            let ep = match endpoint.as_deref().filter(|s| !s.is_empty()) {
                Some(s) => Endpoint::parse(s).ok_or_else(|| anyhow!("unsupported Docker endpoint {s}"))?,
                None => Endpoint::local_default(),
            };
            Ok((DockerClient::new(ep), None))
        }
        ConnectionKind::Ssh(t) => {
            let tunnel = SshTunnel::open(t).await?;
            let client = DockerClient::new(tunnel.endpoint());
            Ok((client, Some(tunnel)))
        }
    }
}

fn describe(cfg: &ConnectionConfig, ep: &Endpoint) -> String {
    match &cfg.kind {
        ConnectionKind::Ssh(t) => format!("ssh {}{}", t.target, t.port.map(|p| format!(":{p}")).unwrap_or_default()),
        ConnectionKind::Local { .. } => ep.describe(),
    }
}

/// A plain-language fix for errors that match.
struct Hint {
    matches: fn(&str) -> bool,
    text: &'static str,
}

/// OS errors are matched by their number, because the text around it is in
/// the system's language (`Das System kann die angegebene Datei nicht finden. (os error 2)`).
fn os_error(msg: &str) -> Option<i32> {
    let (_, rest) = msg.rsplit_once("(os error ")?;
    rest.split(')').next()?.parse().ok()
}

const HINTS: &[Hint] = &[
    Hint {
        matches: |m| m.contains("permission denied") && m.contains("sock"),
        text: "The user cannot read the Docker socket. Add it to the `docker` group on the host (sudo usermod -aG docker <user>), then reconnect.",
    },
    Hint {
        matches: |m| m.contains("permission denied (publickey"),
        text: "SSH rejected the key. Check that `ssh <target>` works in a terminal without a password prompt.",
    },
    Hint {
        matches: |m| m.contains("could not resolve hostname"),
        text: "The host name could not be resolved. Check the address or your ~/.ssh/config alias.",
    },
    Hint {
        matches: |m| m.contains("host key verification failed"),
        text: "The server's host key is not trusted yet. Connect once with `ssh <target>` in a terminal to accept it.",
    },
    Hint {
        // Not found (2) on every platform, or "no such file" from a remote shell.
        matches: |m| m.contains("docker") && (os_error(m) == Some(2) || m.contains("no such file or directory")),
        text: "No Docker socket was found. Is Docker running?",
    },
    Hint {
        // Connection refused: 111 on Linux, 61 on macOS, 10061 on Windows.
        matches: |m| m.contains("docker") && matches!(os_error(m), Some(111 | 61 | 10061)),
        text: "Nothing answers at the Docker address. Is Docker running, and is the address right?",
    },
    Hint {
        // Access denied: 13 on Unix, 5 on Windows (e.g. the Docker Desktop pipe of another user).
        matches: |m| m.contains("docker") && matches!(os_error(m), Some(13 | 5)),
        text: "This user may not open the Docker socket. On Windows, start Docker Desktop as this user; elsewhere add the user to the `docker` group.",
    },
];

/// Adds a plain-language fix to common errors.
fn explain(msg: &str) -> String {
    let lower = msg.to_lowercase();
    match HINTS.iter().find(|h| (h.matches)(&lower)) {
        Some(h) => format!("{msg}\n{}", h.text),
        None => msg.to_string(),
    }
}
/// Whether changes are allowed on a connection.
#[derive(Clone, Copy, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Access {
    pub writable: bool,
    /// Read-only for every connection, set when Stackline was started.
    pub forced: bool,
}

static FORCE_READ_ONLY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Makes every connection read-only for as long as Stackline runs (`--read-only`).
pub fn force_read_only() {
    FORCE_READ_ONLY.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// `--read-only` or `STACKLINE_READ_ONLY=1`: nothing can be changed.
pub fn read_only_forced() -> bool {
    FORCE_READ_ONLY.load(std::sync::atomic::Ordering::Relaxed)
        || crate::config::env_var("READ_ONLY").is_some_and(|v| !matches!(v.as_str(), "" | "0" | "false" | "no"))
}

/// Owns configuration, the log store and all opened connections.
pub struct Manager {
    paths: Paths,
    config: RwLock<AppConfig>,
    pub store: Arc<Store>,
    pub alerts: Alerts,
    runtimes: Mutex<HashMap<String, Arc<Runtime>>>,
    /// Services whose stored lines are being deleted, as (connection, service).
    deleting: Arc<Mutex<std::collections::HashSet<(String, String)>>>,
    /// Why the last cleanup of the store failed, until one succeeds again.
    maintenance_error: Mutex<Option<String>>,
    /// The settings file could not be read at startup and was set aside.
    pub config_warning: Option<String>,
}

impl Manager {
    pub fn new(paths: Paths) -> Result<Arc<Manager>> {
        let (config, config_warning) = AppConfig::load_or_set_aside(&paths.config)?;
        let store = Arc::new(Store::open(&paths.store)?);
        let m = Arc::new(Manager {
            paths,
            config: RwLock::new(config),
            store,
            alerts: Alerts::default(),
            runtimes: Mutex::new(HashMap::new()),
            deleting: Arc::default(),
            maintenance_error: Mutex::default(),
            config_warning,
        });
        let store = m.store.clone();
        tokio::task::spawn_blocking(move || {
            if let Err(e) = store.upgrade() {
                tracing::warn!("could not upgrade the log store: {e:#}");
            }
        });
        m.clone().spawn_retention();
        m.clone().spawn_alerts();
        Ok(m)
    }

    pub fn config(&self) -> AppConfig {
        self.config.read().unwrap().clone()
    }

    /// Whether a connection may be changed, and whether read-only is forced
    /// for every connection (`--read-only` or `STACKLINE_READ_ONLY`).
    /// Changes are only allowed while the connection reaches the server
    /// they were allowed for.
    /// The state of every opened connection, by id. Connections that are
    /// not opened (log collection switched off at start) are left out.
    pub fn states(&self) -> HashMap<String, ConnState> {
        self.runtimes.lock().unwrap().iter().map(|(id, rt)| (id.clone(), rt.state())).collect()
    }

    pub fn access(&self, id: &str) -> Access {
        let forced = read_only_forced();
        let host = self.runtimes.lock().unwrap().get(id).and_then(|r| r.identity());
        Access { writable: !forced && self.config.read().unwrap().allows_changes(id, host.as_deref()), forced }
    }

    /// Switches a connection's read-only mode off (`writable`) or on.
    pub fn set_writable(&self, id: &str, writable: bool) -> Result<Access> {
        if writable && read_only_forced() {
            anyhow::bail!("Stackline was started read-only, so no connection can be changed.");
        }
        let host = self.runtimes.lock().unwrap().get(id).and_then(|r| r.identity());
        if writable && host.is_none() {
            anyhow::bail!("Wait until Stackline is connected: changes are allowed for the server it reaches.");
        }
        self.update_config(|c| {
            c.writable.remove(id);
            if let (true, Some(h)) = (writable, host) {
                c.writable.insert(id.to_string(), h);
            }
        })?;
        Ok(self.access(id))
    }

    pub fn store_path(&self) -> &std::path::Path {
        &self.paths.store
    }

    pub fn update_config(&self, f: impl FnOnce(&mut AppConfig)) -> Result<AppConfig> {
        let mut c = self.config.write().unwrap();
        f(&mut c);
        c.save(&self.paths.config)?;
        Ok(c.clone())
    }

    /// Returns the running runtime for a connection, starting it on first use.
    pub fn runtime(self: &Arc<Self>, id: &str) -> Option<Arc<Runtime>> {
        let mut map = self.runtimes.lock().unwrap();
        let cfg = self.config.read().unwrap().connections.iter().find(|c| c.id == id).cloned()?;
        if let Some(rt) = map.get(id) {
            if rt.cfg == cfg {
                return Some(rt.clone());
            }
            for t in rt.tasks.lock().unwrap().drain(..) {
                t.abort();
            }
        }
        let rt = Arc::new(Runtime::new(cfg));
        self.start(rt.clone());
        map.insert(id.to_string(), rt.clone());
        Some(rt)
    }

    /// Starts every saved connection when the setting asks for it, so their
    /// logs are collected even before anyone opens them. Logs that were never
    /// read are often the ones needed after a crash.
    pub fn open_all(self: &Arc<Self>) {
        let cfg = self.config();
        if cfg.settings.collect_at_start {
            for c in &cfg.connections {
                self.runtime(&c.id);
            }
        }
    }

    pub fn stop(&self, id: &str) {
        if let Some(rt) = self.runtimes.lock().unwrap().remove(id) {
            for t in rt.tasks.lock().unwrap().drain(..) {
                t.abort();
            }
        }
    }

    /// Stops every connection and its ssh process. Call before exiting.
    pub fn shutdown(&self) {
        for (_, rt) in self.runtimes.lock().unwrap().drain() {
            for t in rt.tasks.lock().unwrap().drain(..) {
                t.abort();
            }
            if let Ok(mut guard) = rt.client.try_lock()
                && let Some((_, Some(tunnel))) = guard.as_mut()
            {
                tunnel.kill();
            }
        }
    }

    fn start(self: &Arc<Self>, rt: Arc<Runtime>) {
        let m = self.clone();
        let r = rt.clone();
        let state_task = tokio::spawn(async move {
            loop {
                let settings = m.config().settings;
                r.refresh(&settings).await;
                let wait = if r.state().status == Status::Error { 5 } else { settings.refresh_secs.max(2) };
                tokio::time::sleep(Duration::from_secs(wait as u64)).await;
            }
        });
        let m = self.clone();
        let r = rt.clone();
        let log_task = tokio::spawn(async move {
            let mut collector = Collector::new(&r.cfg.id, m.store.clone());
            let mut events = EventPoller::new(&r.cfg.id, m.store.clone());
            let mut bound: Option<String> = None;
            let mut deploys_at = 0;
            loop {
                let settings = m.config().settings;
                let snap = r.snapshot();
                if let (Some(snap), Ok(client)) = (snap, r.client().await) {
                    // Lines stored under this connection must come from the host it reaches now.
                    // Checked when the identity is first seen or changes, not on every poll.
                    if let Some(identity) = snap.identity().filter(|i| bound.as_ref() != Some(i)) {
                        let (store, conn, id2) = (m.store.clone(), r.cfg.id.clone(), identity.clone());
                        match tokio::task::spawn_blocking(move || store.check_host(&conn, &id2)).await {
                            Ok(Ok(HostCheck::Changed)) => {
                                // Nothing is read until the user says what happens to the old
                                // lines; asked again on every poll until then.
                                if !std::mem::replace(&mut r.state.write().unwrap().other_host, true) {
                                    tracing::warn!("{} now reaches another host; collecting waits for your answer", r.cfg.name);
                                }
                                tokio::time::sleep(Duration::from_secs(settings.log_poll_secs.max(1) as u64)).await;
                                continue;
                            }
                            Ok(Ok(_)) => {
                                r.state.write().unwrap().other_host = false;
                                bound = Some(identity);
                            }
                            Ok(Err(e)) => tracing::warn!("could not check the host of {}: {e:#}", r.cfg.name),
                            Err(_) => {}
                        }
                    }
                    let retention = settings.retention_days.max(1) as i64 * 86_400_000_000;
                    // Deploys: once per new snapshot.
                    if snap.fetched_at != deploys_at {
                        deploys_at = snap.fetched_at;
                        let (store, conn, snap2) = (m.store.clone(), r.cfg.id.clone(), snap.clone());
                        let from = chrono::Utc::now().timestamp_micros() - retention;
                        if let Ok(Err(e)) = tokio::task::spawn_blocking(move || crate::deploys::record(&store, &conn, &snap2, from)).await {
                            tracing::warn!("could not record the deploys of {}: {e:#}", r.cfg.name);
                        }
                    }
                    let collect = m.config().collect.remove(&r.cfg.id).unwrap_or_default();
                    let sources = snap.log_sources().into_iter().filter(|s| collect.wants(&s.service)).collect();
                    let mut report = collector.poll(&client, sources, retention).await;
                    if let Err(e) = events.poll(&client, &snap, retention).await {
                        report.errors.push(format!("container events: {e:#}"));
                    }
                    let mut st = r.state.write().unwrap();
                    st.logs_synced_at = Some(chrono::Utc::now().timestamp_millis());
                    st.log_errors = report.errors;
                }
                tokio::time::sleep(Duration::from_secs(settings.log_poll_secs.max(1) as u64)).await;
            }
        });
        rt.tasks.lock().unwrap().extend([state_task, log_task]);
    }

    /// Checks the error rate of every opened connection every 15 seconds.
    fn spawn_alerts(self: Arc<Self>) {
        tokio::spawn(async move {
            loop {
                let cfg = self.config();
                let s = cfg.settings;
                let open: Vec<String> = if s.alert_enabled { self.runtimes.lock().unwrap().keys().cloned().collect() } else { vec![] };
                self.alerts.retain(&open);
                for id in open {
                    let name = cfg.connections.iter().find(|c| c.id == id).map(|c| c.name.clone()).unwrap_or_else(|| id.clone());
                    let now = chrono::Utc::now().timestamp_micros();
                    let from = now - s.alert_window_mins.clamp(1, 60) as i64 * 60_000_000;
                    let store = self.store.clone();
                    let conn = id.clone();
                    match tokio::task::spawn_blocking(move || store.error_rate(&conn, from, now)).await {
                        Ok(Ok(rate)) => self.alerts.update(&id, &name, rate, &s, now / 1000),
                        Ok(Err(e)) => tracing::warn!("could not count the errors of {name}: {e:#}"),
                        Err(_) => {}
                    }
                }
                tokio::time::sleep(Duration::from_secs(15)).await;
            }
        });
    }

    /// Stops or resumes collecting services of a connection. Services that are
    /// collected again start from now, instead of reading everything they
    /// logged in between.
    pub fn set_collect(&self, id: &str, next: crate::config::Collect) -> Result<()> {
        let mut before = None;
        self.update_config(|c| {
            before = Some(c.collect.get(id).cloned().unwrap_or_default());
            if next == crate::config::Collect::default() {
                c.collect.remove(id);
            } else {
                c.collect.insert(id.to_string(), next.clone());
            }
        })?;
        let before = before.unwrap_or_default();
        let rt = self.runtimes.lock().unwrap().get(id).cloned();
        if let Some(snap) = rt.and_then(|r| r.snapshot()) {
            let now = chrono::Utc::now().timestamp_micros();
            for src in snap.log_sources() {
                if !before.wants(&src.service) && next.wants(&src.service) {
                    self.store.set_cursor(id, &src.key, now)?;
                }
            }
        }
        Ok(())
    }

    /// Deletes the stored lines of a service in the background: on a large
    /// store that takes minutes, because every line also leaves the search
    /// index. Returns false when it is already running.
    pub fn clear_service(&self, conn: &str, service: &str) -> bool {
        let key = (conn.to_string(), service.to_string());
        if !self.deleting.lock().unwrap().insert(key.clone()) {
            return false;
        }
        let (store, deleting) = (self.store.clone(), self.deleting.clone());
        tokio::task::spawn_blocking(move || {
            match store.clear_service(&key.0, &key.1) {
                Ok(n) => tracing::info!("deleted {n} stored lines of {}", key.1),
                Err(e) => tracing::warn!("could not delete the stored lines of {}: {e:#}", key.1),
            }
            deleting.lock().unwrap().remove(&key);
        });
        true
    }

    /// Why the last cleanup of the log store failed, if it did.
    pub fn maintenance_error(&self) -> Option<String> {
        self.maintenance_error.lock().unwrap().clone()
    }

    /// The services of a connection whose stored lines are being deleted.
    pub fn deleting(&self, conn: &str) -> Vec<String> {
        self.deleting.lock().unwrap().iter().filter(|(c, _)| c == conn).map(|(_, s)| s.clone()).collect()
    }

    fn spawn_retention(self: Arc<Self>) {
        tokio::spawn(async move {
            loop {
                let s = self.config().settings;
                let before = chrono::Utc::now().timestamp_micros() - s.retention_days.max(1) as i64 * 86_400_000_000;
                let store = self.store.clone();
                let r = tokio::task::spawn_blocking(move || store.retain(before, s.max_store_mb * 1024 * 1024)).await;
                // A failing cleanup (a full disk, say) lets the store grow past
                // its limit, so it is logged and shown in Preferences.
                let error = match r {
                    Ok(Ok(_)) => None,
                    Ok(Err(e)) => Some(format!("{e:#}")),
                    Err(e) => Some(e.to_string()),
                };
                if let Some(e) = &error {
                    tracing::warn!("could not clean up the log store: {e}");
                }
                *self.maintenance_error.lock().unwrap() = error;
                // Every minute: a host with chatty services can write a lot in an hour.
                tokio::time::sleep(Duration::from_secs(60)).await;
            }
        });
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestStep {
    pub label: String,
    pub ok: bool,
    pub detail: Option<String>,
    pub ms: u64,
}

/// Checks a connection step by step without saving or starting it.
pub async fn test_connection(cfg: &ConnectionConfig) -> Vec<TestStep> {
    let mut steps = Vec::new();
    let t = Instant::now();
    let label = match &cfg.kind {
        ConnectionKind::Ssh(s) => format!("SSH to {} and reach {}", s.target, s.socket),
        ConnectionKind::Local { .. } => "Open the local Docker socket".to_string(),
    };
    let opened = open(cfg).await;
    let (client, tunnel) = match opened {
        Ok(v) => {
            let detail = v.1.as_ref().and_then(|t| t.warning()).map(str::to_string);
            steps.push(TestStep { label, ok: true, detail, ms: t.elapsed().as_millis() as u64 });
            v
        }
        Err(e) => {
            steps.push(TestStep { label, ok: false, detail: Some(explain(&format!("{e:#}"))), ms: t.elapsed().as_millis() as u64 });
            return steps;
        }
    };
    let t = Instant::now();
    match client.get_json::<serde_json::Value>("/version").await {
        Ok(v) => steps.push(TestStep {
            label: format!(
                "{} {} (API {})",
                snapshot::engine_name(&v),
                v["Version"].as_str().unwrap_or("?"),
                v["ApiVersion"].as_str().unwrap_or("?")
            ),
            ok: true,
            detail: None,
            ms: t.elapsed().as_millis() as u64,
        }),
        Err(e) => {
            let hint = tunnel.as_ref().and_then(|t| t.last_message());
            let msg = match hint {
                Some(h) => format!("{e:#} (ssh: {h})"),
                None => format!("{e:#}"),
            };
            steps.push(TestStep {
                label: "Reach the Docker API".into(),
                ok: false,
                detail: Some(explain(&msg)),
                ms: t.elapsed().as_millis() as u64,
            });
            return steps;
        }
    }
    let t = Instant::now();
    match client.get_json::<serde_json::Value>("/info").await {
        Ok(v) => {
            let swarm = v["Swarm"]["LocalNodeState"].as_str().unwrap_or("inactive");
            let manager = v["Swarm"]["ControlAvailable"].as_bool().unwrap_or(false);
            let label = match (swarm, manager) {
                ("active", true) => "Swarm mode, manager node".to_string(),
                ("active", false) => "Swarm mode, worker node (connect to a manager for services)".to_string(),
                _ => format!("Plain Docker, {} containers", v["Containers"].as_u64().unwrap_or(0)),
            };
            steps.push(TestStep { label, ok: true, detail: None, ms: t.elapsed().as_millis() as u64 });
        }
        Err(e) => steps.push(TestStep {
            label: "Read host info".into(),
            ok: false,
            detail: Some(format!("{e:#}")),
            ms: t.elapsed().as_millis() as u64,
        }),
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_get_a_fix_in_any_system_language() {
        let german = "could not reach Docker at npipe:////./pipe/dockerDesktopLinuxEngine: Das System kann die angegebene Datei nicht finden. (os error 2)";
        assert!(explain(german).ends_with("Is Docker running?"), "{}", explain(german));
        let refused = "could not reach Docker at tcp://127.0.0.1:2375: Es konnte keine Verbindung hergestellt werden (os error 10061)";
        assert!(explain(refused).contains("Nothing answers"), "{}", explain(refused));
        let denied = "could not reach Docker at unix:///var/run/docker.sock: Permission denied (os error 13)";
        assert!(explain(denied).contains("docker` group"), "{}", explain(denied));
        assert!(explain("ssh: deploy@host: Permission denied (publickey).").contains("SSH rejected the key"));
        // Unrelated errors stay as they are.
        assert_eq!(explain("Docker returned 500 for /info: boom"), "Docker returned 500 for /info: boom");
        assert_eq!(os_error("x (os error 2) y"), Some(2));
        assert_eq!(os_error("no number here"), None);
    }

    #[tokio::test]
    async fn every_saved_connection_collects_from_the_start_unless_switched_off() {
        let dir = std::env::temp_dir().join(format!("stackline-open-all-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let paths = Paths::in_dir(&dir);
        let mut cfg = AppConfig::default();
        // Nothing listens there; the connections only have to start.
        let local = |id: &str| ConnectionConfig {
            id: id.into(),
            name: id.into(),
            kind: ConnectionKind::Local { endpoint: Some("tcp://127.0.0.1:9".into()) },
        };
        cfg.connections = vec![local("a"), local("b")];
        cfg.settings.collect_at_start = false;
        cfg.save(&paths.config).unwrap();
        let m = Manager::new(paths).unwrap();
        m.open_all();
        assert!(m.runtimes.lock().unwrap().is_empty());

        m.update_config(|c| c.settings.collect_at_start = true).unwrap();
        m.open_all();
        let mut open: Vec<String> = m.runtimes.lock().unwrap().keys().cloned().collect();
        open.sort();
        assert_eq!(open, ["a", "b"]);
        m.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
