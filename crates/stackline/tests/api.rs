//! The HTTP layer, driven without a socket: sign-in, the host check,
//! settings validation and what deleting a connection cleans up.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use stackline::update::Updater;
use stackline::{AppState, router};
use stackline_core::config::Paths;
use stackline_core::runtime::Manager;
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef";
const HOST: &str = "127.0.0.1:7070";

struct App {
    router: Router,
    state: Arc<AppState>,
    dir: std::path::PathBuf,
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn app() -> App {
    app_with(None)
}

/// An app listening beyond this computer (`--host`) on this port.
fn app_with(ip_hosts: Option<u16>) -> App {
    // A counter, because tests run in parallel and macOS clocks tick in microseconds.
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("stackline-api-test-{}-{nanos}-{n}", std::process::id()));
    let manager = Manager::new(Paths::in_dir(&dir)).unwrap();
    let state = Arc::new(AppState {
        manager,
        token: TOKEN.into(),
        desktop: false,
        allowed_hosts: vec![HOST.into()],
        ip_hosts,
        updater: Updater::new(None),
    });
    App { router: router(state.clone()), state, dir }
}

/// A signed-in request to this app's own address.
fn req(method: &str, path: &str, body: Option<Value>) -> Request<Body> {
    let mut b =
        Request::builder().method(method).uri(path).header(header::HOST, HOST).header(header::COOKIE, format!("stackline_token={TOKEN}"));
    let body = match body {
        Some(v) => {
            b = b.header(header::CONTENT_TYPE, "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    b.body(body).unwrap()
}

async fn send(app: &App, r: Request<Body>) -> (StatusCode, Value) {
    let res = app.router.clone().oneshot(r).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let body = serde_json::from_slice(&bytes).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
    (status, body)
}

#[tokio::test]
async fn the_api_needs_the_session_token() {
    let app = app();
    let anonymous = Request::builder().uri("/api/meta").header(header::HOST, HOST).body(Body::empty()).unwrap();
    let (status, body) = send(&app, anonymous).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");

    let (status, body) = send(&app, req("GET", "/api/meta", None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(body["desktop"], false);

    // The header form, used during UI development.
    let with_header =
        Request::builder().uri("/api/meta").header(header::HOST, HOST).header("x-stackline-token", TOKEN).body(Body::empty()).unwrap();
    assert_eq!(send(&app, with_header).await.0, StatusCode::OK);

    // A tab signed in by swarmdash, the name before Stackline, stays signed in after the update.
    let old_cookie = Request::builder()
        .uri("/api/meta")
        .header(header::HOST, HOST)
        .header(header::COOKIE, format!("theme=dark; swarmdash_token={TOKEN}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&app, old_cookie).await.0, StatusCode::OK);
    let wrong = Request::builder()
        .uri("/api/meta")
        .header(header::HOST, HOST)
        .header(header::COOKIE, "swarmdash_token=0000")
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&app, wrong).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn only_answers_on_its_own_address() {
    let app = app();
    let elsewhere = Request::builder()
        .uri("/api/meta")
        .header(header::HOST, "dashboard.example.com")
        .header(header::COOKIE, format!("stackline_token={TOKEN}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&app, elsewhere).await.0, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn pages_from_other_ports_cannot_change_anything() {
    let app = app();
    let from = |origin: &str, site: &str| {
        let mut r = req("POST", "/api/store/clear", None);
        r.headers_mut().insert(header::ORIGIN, origin.parse().unwrap());
        r.headers_mut().insert("sec-fetch-site", site.parse().unwrap());
        r
    };
    // The browser sends the session cookie to every port of this computer.
    let (status, body) = send(&app, from("http://127.0.0.1:3000", "same-site")).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, _) = send(&app, from("http://evil.example", "cross-site")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Stackline's own page.
    let (status, body) = send(&app, from(&format!("http://{HOST}"), "same-origin")).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
}

#[tokio::test]
async fn every_response_carries_the_security_headers() {
    let app = app();
    for r in [req("GET", "/api/meta", None), req("GET", "/", None), Request::builder().uri("/api/meta").body(Body::empty()).unwrap()] {
        let res = app.router.clone().oneshot(r).await.unwrap();
        let h = res.headers();
        let csp = h.get("content-security-policy").expect("a CSP").to_str().unwrap();
        assert!(csp.contains("frame-ancestors 'none'") && csp.contains("script-src 'self'"), "{csp}");
        assert_eq!(h["x-frame-options"], "DENY");
        assert_eq!(h["x-content-type-options"], "nosniff");
    }
}

#[tokio::test]
async fn saving_an_export_needs_a_post() {
    let app = app();
    let path = "/api/c/none/logs/export?from=0&to=1";
    // A GET only streams the file back; it never writes one.
    let res = app.router.clone().oneshot(req("GET", &format!("{path}&save=true"), None)).await.unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    let (status, _) = send(&app, req("POST", path, None)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "the route exists and checks the connection");
    let (status, _) = send(&app, req("PUT", path, None)).await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn listening_on_the_network_answers_ip_addresses_but_no_names() {
    let at = |app: &App, host: &str| {
        let r = Request::builder()
            .uri("/api/meta")
            .header(header::HOST, host)
            .header(header::COOKIE, format!("stackline_token={TOKEN}"))
            .body(Body::empty())
            .unwrap();
        let router = app.router.clone();
        async move { router.oneshot(r).await.unwrap().status() }
    };
    let app = app_with(Some(7070));
    assert_eq!(at(&app, "192.168.1.20:7070").await, StatusCode::OK);
    assert_eq!(at(&app, "[fd00::5]:7070").await, StatusCode::OK);
    assert_eq!(at(&app, "192.168.1.20:8080").await, StatusCode::FORBIDDEN);
    assert_eq!(at(&app, "attacker.example:7070").await, StatusCode::FORBIDDEN);
    // On this computer only, an IP address of the network is refused like a name.
    assert_eq!(at(&app_with(None), "192.168.1.20:7070").await, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn the_link_with_the_token_signs_the_browser_in() {
    let app = app();
    let open = Request::builder().uri(format!("/?token={TOKEN}#logs")).header(header::HOST, HOST).body(Body::empty()).unwrap();
    let res = app.router.clone().oneshot(open).await.unwrap();
    assert!(res.status().is_redirection(), "{}", res.status());
    let cookie = res.headers().get(header::SET_COOKIE).unwrap().to_str().unwrap();
    assert!(cookie.starts_with(&format!("stackline_token={TOKEN};")), "{cookie}");
    assert!(cookie.contains("HttpOnly"), "{cookie}");

    // A wrong token signs nobody in.
    let wrong = Request::builder().uri("/?token=nope").header(header::HOST, HOST).body(Body::empty()).unwrap();
    let res = app.router.clone().oneshot(wrong).await.unwrap();
    assert!(res.headers().get(header::SET_COOKIE).is_none());
}

#[tokio::test]
async fn settings_are_checked_before_they_are_saved() {
    let app = app();
    let (_, mut s) = send(&app, req("GET", "/api/settings", None)).await;
    assert_eq!(s["retentionDays"], 2);

    s["retentionDays"] = json!(0);
    let (status, body) = send(&app, req("PUT", "/api/settings", Some(s.clone()))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].as_str().unwrap().contains("1 to 90"), "{body}");

    for mb in [99, 2 * 1024 * 1024] {
        let mut big = s.clone();
        big["retentionDays"] = json!(14);
        big["maxStoreMb"] = json!(mb);
        let (status, body) = send(&app, req("PUT", "/api/settings", Some(big))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{mb} MB: {body}");
    }

    s["retentionDays"] = json!(14);
    s["theme"] = json!("dark");
    let (status, body) = send(&app, req("PUT", "/api/settings", Some(s))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(app.state.manager.config().settings.retention_days, 14);
    assert_eq!(app.state.manager.config().settings.theme, "dark");
}

#[tokio::test]
async fn deleting_a_connection_forgets_its_pins_and_its_collect_choice() {
    let app = app();
    let input = json!({ "name": "Prod EU", "kind": "ssh", "target": "deploy@203.0.113.10", "socket": "/var/run/docker.sock" });
    let (status, c) = send(&app, req("POST", "/api/connections", Some(input))).await;
    assert_eq!(status, StatusCode::OK, "{c}");
    assert_eq!(c["id"], "prod-eu");

    let (status, _) = send(&app, req("PUT", "/api/c/prod-eu/pins", Some(json!(["shop/api"])))).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send(&app, req("PUT", "/api/c/prod-eu/collect", Some(json!({ "only": true, "services": ["shop_api"] })))).await;
    assert_eq!(status, StatusCode::OK);
    let cfg = app.state.manager.config();
    assert_eq!(cfg.pins["prod-eu"], vec!["shop/api"]);
    assert!(cfg.collect["prod-eu"].only);

    let (status, _) = send(&app, req("DELETE", "/api/connections/prod-eu", None)).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let cfg = app.state.manager.config();
    assert!(cfg.connections.iter().all(|c| c.id != "prod-eu"));
    assert!(!cfg.pins.contains_key("prod-eu"), "pins stayed behind: {:?}", cfg.pins);
    assert!(!cfg.collect.contains_key("prod-eu"), "the collect choice stayed behind: {:?}", cfg.collect);

    // Bad input never reaches the config.
    let (status, body) =
        send(&app, req("POST", "/api/connections", Some(json!({ "name": "x", "kind": "ssh", "target": "-oProxyCommand=evil" })))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn the_state_of_every_opened_connection_is_listed() {
    let app = app();
    for (name, port) in [("One", 9), ("Two", 10)] {
        let input = json!({ "name": name, "kind": "local", "endpoint": format!("tcp://127.0.0.1:{port}") });
        let (status, c) = send(&app, req("POST", "/api/connections", Some(input))).await;
        assert_eq!(status, StatusCode::OK, "{c}");
    }
    let (status, states) = send(&app, req("GET", "/api/connections/states", None)).await;
    assert_eq!(status, StatusCode::OK, "{states}");
    for id in ["one", "two"] {
        let s = &states[id]["status"];
        assert!(matches!(s.as_str(), Some("connecting" | "connected" | "error")), "{id}: {states}");
    }
    app.state.manager.shutdown();
}

#[tokio::test]
async fn a_connection_is_read_only_until_switched_and_again_on_another_host() {
    let app = app();
    let input = json!({ "name": "Prod EU", "kind": "ssh", "target": "deploy@203.0.113.10", "socket": "/var/run/docker.sock" });
    let (status, c) = send(&app, req("POST", "/api/connections", Some(input))).await;
    assert_eq!(status, StatusCode::OK, "{c}");

    // New connections are read-only: a change is refused before Docker is asked.
    let restart = json!({ "action": "restart", "service": "shop_api" });
    let (status, body) = send(&app, req("POST", "/api/c/prod-eu/action", Some(restart.clone()))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body["error"].as_str().unwrap().contains("read-only"), "{body}");
    let (_, snap) = send(&app, req("GET", "/api/c/prod-eu/snapshot", None)).await;
    assert_eq!(snap["access"], json!({ "writable": false, "forced": false }));

    // Changes are allowed for the server the connection reaches, so not before it is connected.
    let (status, a) = send(&app, req("PUT", "/api/c/prod-eu/access", Some(json!({ "writable": true })))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{a}");
    assert!(a["error"].as_str().unwrap().contains("connected"), "{a}");
    assert!(app.state.manager.config().writable.is_empty());

    // Allowed for a server, but the connection does not reach it (here: none): still refused.
    app.state.manager.update_config(|c| drop(c.writable.insert("prod-eu".into(), "engine:A".into()))).unwrap();
    let (status, body) = send(&app, req("POST", "/api/c/prod-eu/action", Some(restart))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (_, snap) = send(&app, req("GET", "/api/c/prod-eu/snapshot", None)).await;
    assert_eq!(snap["access"]["writable"], false);

    // Pointing the connection at another host forgets the switch.
    let other = json!({ "name": "Prod EU", "kind": "ssh", "target": "deploy@203.0.113.11", "socket": "/var/run/docker.sock" });
    let (status, _) = send(&app, req("PUT", "/api/connections/prod-eu", Some(other))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(app.state.manager.config().writable.is_empty());

    // So does deleting it, if it is ever added again under the same name.
    app.state.manager.update_config(|c| drop(c.writable.insert("prod-eu".into(), "engine:A".into()))).unwrap();
    send(&app, req("DELETE", "/api/connections/prod-eu", None)).await;
    assert!(app.state.manager.config().writable.is_empty());
}

/// Connection settings end up as arguments to ssh or as a Docker address, so anything
/// that could pass for an option or reach another program is refused at every way in:
/// creating, editing and testing a connection. None of them may reach the config.
#[tokio::test]
async fn connection_settings_that_could_run_commands_are_refused_everywhere() {
    let app = app();
    let ok = json!({ "name": "Prod EU", "kind": "ssh", "target": "deploy@203.0.113.10", "socket": "/var/run/docker.sock" });
    let (status, c) = send(&app, req("POST", "/api/connections", Some(ok))).await;
    assert_eq!(status, StatusCode::OK, "{c}");
    let saved = app.state.manager.config().connections;

    let ssh = |extra: Value| {
        let mut v = json!({ "name": "x", "kind": "ssh", "target": "deploy@203.0.113.10", "socket": "/var/run/docker.sock" });
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        v
    };
    let attacks = [
        ("target", ssh(json!({ "target": "-oProxyCommand=calc.exe" }))),
        ("target", ssh(json!({ "target": " -oProxyCommand=calc.exe" }))),
        ("target", ssh(json!({ "target": "host;calc.exe" }))),
        ("target", ssh(json!({ "target": "host$(id)" }))),
        ("target", ssh(json!({ "target": "host\nProxyCommand calc" }))),
        ("target", ssh(json!({ "target": "" }))),
        ("jump", ssh(json!({ "jump": "-oProxyCommand=calc.exe" }))),
        ("jump", ssh(json!({ "jump": "bastion,-oProxyCommand=calc" }))),
        ("identity", ssh(json!({ "identity": "-oProxyCommand=calc.exe" }))),
        ("identity", ssh(json!({ "identity": "key\u{0}file" }))),
        ("port", ssh(json!({ "port": 0 }))),
        ("socket", ssh(json!({ "socket": "/run/docker.sock'; rm -rf / '" }))),
        ("socket", ssh(json!({ "socket": "docker.sock" }))),
        ("socket", ssh(json!({ "socket": "/run/docker.sock\nid" }))),
        ("endpoint", json!({ "name": "x", "kind": "local", "endpoint": "ssh://host" })),
        ("endpoint", json!({ "name": "x", "kind": "local", "endpoint": "tcp://" })),
        ("endpoint", json!({ "name": "x", "kind": "local", "endpoint": "unix://relative.sock" })),
        ("endpoint", json!({ "name": "x", "kind": "local", "endpoint": "tcp://host:2375\r\nX: y" })),
    ];
    for (field, input) in attacks {
        for (method, path) in [("POST", "/api/connections"), ("PUT", "/api/connections/prod-eu"), ("POST", "/api/connections/test")] {
            let (status, body) = send(&app, req(method, path, Some(input.clone()))).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{method} {path} accepted bad {field}: {input} -> {body}");
            assert!(body["error"].is_string(), "{body}");
        }
    }
    assert_eq!(app.state.manager.config().connections, saved, "a refused change reached the config");

    // A kind this build does not know is refused by the type, not trusted.
    let unknown = json!({ "name": "x", "kind": "tailscale", "target": "host" });
    let (status, _) = send(&app, req("POST", "/api/connections", Some(unknown))).await;
    assert!(status.is_client_error(), "{status}");
    assert_eq!(app.state.manager.config().connections, saved);
}
