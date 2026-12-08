//! Routing, sign-in and the embedded UI.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Redirect, Response};
use rust_embed::RustEmbed;

use crate::AppState;

#[derive(RustEmbed)]
#[folder = "../../ui/dist"]
struct Assets;

const COOKIE: &str = "stackline_token";
/// The cookie set by swarmdash, the name before Stackline. A tab that was open
/// across the update to Stackline still sends it.
const OLD_COOKIE: &str = "swarmdash_token";
/// The token as a header, sent by the UI during development. A custom header
/// cannot be sent by another site without a CORS preflight, which Stackline
/// never answers, so it also proves the request comes from Stackline's own UI.
const TOKEN_HEADER: &str = "x-stackline-token";

/// What the browser may load and who may frame the page. Inline styles are
/// allowed because Svelte templates use `style` attributes; scripts are not.
const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; \
                   font-src 'self'; connect-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

/// Headers sent with every response.
const SECURITY_HEADERS: [(&str, &str); 4] = [
    ("content-security-policy", CSP),
    ("x-frame-options", "DENY"),
    ("x-content-type-options", "nosniff"),
    ("referrer-policy", "no-referrer"),
];

pub fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .nest("/api", crate::api::router())
        .fallback(static_file)
        .layer(middleware::from_fn_with_state(state.clone(), guard))
        .layer(middleware::from_fn(security_headers))
        .with_state(state)
}

/// Only answers requests addressed to this machine, only API calls that carry
/// the session token, and only API calls made by Stackline's own page.
async fn guard(State(st): State<Arc<AppState>>, req: Request, next: Next) -> Response {
    let host = header_str(req.headers(), header::HOST).unwrap_or("");
    let ip_host = st.ip_hosts.is_some_and(|port| host.parse::<std::net::SocketAddr>().is_ok_and(|a| a.port() == port));
    if !ip_host && !st.allowed_hosts.iter().any(|h| h == host) {
        return (StatusCode::FORBIDDEN, "Stackline only answers on its own address").into_response();
    }
    let path = req.uri().path().to_string();
    if let Some(t) = query_param(req.uri(), "token")
        && same_secret(&t, &st.token)
    {
        let mut res = Redirect::to(&path).into_response();
        let cookie = format!("{COOKIE}={}; Path=/; HttpOnly; SameSite=Strict", st.token);
        res.headers_mut().insert(header::SET_COOKIE, HeaderValue::from_str(&cookie).unwrap());
        return res;
    }
    if path.starts_with("/api/") {
        if !authorized(req.headers(), &st.token) {
            return (StatusCode::UNAUTHORIZED, "Open Stackline with the link printed when it started.").into_response();
        }
        if !from_own_page(req.method(), req.headers(), host) {
            return (StatusCode::FORBIDDEN, "Stackline only takes requests from its own page.").into_response();
        }
    }
    next.run(req).await
}

async fn security_headers(req: Request, next: Next) -> Response {
    let mut res = next.run(req).await;
    let headers = res.headers_mut();
    for (name, value) in SECURITY_HEADERS {
        headers.insert(HeaderName::from_static(name), HeaderValue::from_static(value));
    }
    res
}

fn header_str(h: &HeaderMap, name: impl header::AsHeaderName) -> Option<&str> {
    h.get(name).and_then(|v| v.to_str().ok())
}

fn authorized(h: &HeaderMap, token: &str) -> bool {
    if header_str(h, TOKEN_HEADER).is_some_and(|t| same_secret(t, token)) {
        return true;
    }
    h.get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|c| c.trim().split_once('='))
        .any(|(k, v)| (k == COOKIE || k == OLD_COOKIE) && same_secret(v, token))
}

/// Whether a signed-in request was made by Stackline's own page.
///
/// Cookies are shared by every port of a host, so a page served from another
/// port of this computer sends the session cookie too. Browsers say where a
/// request comes from: `Sec-Fetch-Site` for every request, and `Origin` for
/// those that change something. Clients without a browser send neither.
fn from_own_page(method: &Method, h: &HeaderMap, host: &str) -> bool {
    if h.contains_key(TOKEN_HEADER) {
        return true;
    }
    if header_str(h, "sec-fetch-site").is_some_and(|site| !matches!(site, "same-origin" | "none")) {
        return false;
    }
    let changes = !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS);
    match header_str(h, header::ORIGIN) {
        Some(origin) if changes => origin_host(origin) == Some(host),
        _ => true,
    }
}

/// `host:port` of an origin such as `http://127.0.0.1:7070`.
fn origin_host(origin: &str) -> Option<&str> {
    origin.strip_prefix("http://").or_else(|| origin.strip_prefix("https://"))
}

/// Compares secrets in a time that does not depend on where they differ.
fn same_secret(given: &str, secret: &str) -> bool {
    given.len() == secret.len() && given.bytes().zip(secret.bytes()).fold(0u8, |diff, (a, b)| diff | (a ^ b)) == 0
}

fn query_param(uri: &Uri, key: &str) -> Option<String> {
    uri.query()?.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == key).then(|| v.to_string())
    })
}

async fn static_file(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let (file, path) = match Assets::get(path) {
        Some(f) if !path.is_empty() => (f, path.to_string()),
        _ => match Assets::get("index.html") {
            Some(f) => (f, "index.html".to_string()),
            None => return StatusCode::NOT_FOUND.into_response(),
        },
    };
    let mime = mime_guess::from_path(&path).first_or_octet_stream();
    let cache = if path.starts_with("assets/") { "public, max-age=31536000, immutable" } else { "no-cache" };
    // A release build embeds the files: serve them from the binary instead of
    // copying every file on every request.
    let body = match file.data {
        std::borrow::Cow::Borrowed(b) => Body::from(axum::body::Bytes::from_static(b)),
        std::borrow::Cow::Owned(v) => Body::from(v),
    };
    Response::builder().header(header::CONTENT_TYPE, mime.as_ref()).header(header::CACHE_CONTROL, cache).body(body).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        pairs.iter().map(|(k, v)| (HeaderName::from_static(k), HeaderValue::from_static(v))).collect()
    }

    #[test]
    fn secrets_match_only_when_equal() {
        assert!(same_secret("abc123", "abc123"));
        assert!(!same_secret("abc124", "abc123"));
        assert!(!same_secret("abc12", "abc123"));
        assert!(!same_secret("", "abc123"));
    }

    #[test]
    fn own_page_is_told_apart_from_other_pages() {
        let host = "127.0.0.1:7070";
        let own = |m: Method, h: &[(&'static str, &'static str)]| from_own_page(&m, &headers(h), host);
        // Scripts and curl send neither header.
        assert!(own(Method::POST, &[]));
        assert!(own(Method::POST, &[("origin", "http://127.0.0.1:7070"), ("sec-fetch-site", "same-origin")]));
        assert!(own(Method::GET, &[("sec-fetch-site", "none")]));
        // Another port of the same computer is the same site, but not the same origin.
        assert!(!own(Method::POST, &[("origin", "http://127.0.0.1:3000")]));
        assert!(!own(Method::POST, &[("sec-fetch-site", "same-site")]));
        assert!(!own(Method::GET, &[("sec-fetch-site", "cross-site")]));
        assert!(!own(Method::DELETE, &[("origin", "null")]));
        // Reads do not need an origin match: their answers cannot be read by another page.
        assert!(own(Method::GET, &[("origin", "http://127.0.0.1:3000")]));
        // The development header can only come from Stackline's UI.
        assert!(own(Method::POST, &[("origin", "http://localhost:5173"), ("x-stackline-token", "t")]));
    }
}
