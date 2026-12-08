//! A deliberately small Docker Engine API client.
//!
//! Everything Stackline reads goes through `get`. The only other request is
//! `post`, used by `actions` alone, and only for a connection whose read-only
//! mode was switched off. Nothing here creates or removes anything.
//!
//! Connections are kept open and reused, so a refresh does not pay for a new
//! connection per request. That matters most over SSH, where a connection can
//! be a new `ssh` process with its own handshake.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::client::conn::http1::SendRequest;
use hyper::header::{CONTENT_TYPE, HOST, USER_AGENT};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde::de::DeserializeOwned;

use super::endpoint::Endpoint;

const JSON_TIMEOUT: Duration = Duration::from_secs(20);
/// How long a request may wait for the response headers. Log and event
/// streams send them at once and the body later.
const HEAD_TIMEOUT: Duration = Duration::from_secs(30);
/// Stopping a container waits for its grace period, which can be long.
const POST_TIMEOUT: Duration = Duration::from_secs(120);
/// Idle connections kept for reuse, and for how long.
const IDLE_MAX: usize = 8;
const IDLE_FOR: Duration = Duration::from_secs(60);

type Sender = SendRequest<Full<Bytes>>;

#[derive(Clone, Debug)]
pub struct DockerClient {
    endpoint: Endpoint,
    pool: Arc<Pool>,
}

impl DockerClient {
    pub fn new(endpoint: Endpoint) -> Self {
        Self { endpoint, pool: Arc::default() }
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// Sends a GET request and returns the response with its body still streaming.
    /// Fails when Docker does not answer with headers within [`HEAD_TIMEOUT`]:
    /// a daemon or tunnel that accepts the connection and then hangs would
    /// otherwise stop log collection for good.
    pub async fn get(&self, path_and_query: &str) -> Result<Response<Incoming>> {
        tokio::time::timeout(HEAD_TIMEOUT, self.send(Method::GET, path_and_query, None))
            .await
            .map_err(|_| anyhow!("Docker did not start answering {path_and_query} within {HEAD_TIMEOUT:?}"))?
    }

    /// GET a JSON document.
    pub async fn get_json<T: DeserializeOwned>(&self, path_and_query: &str) -> Result<T> {
        let fut = async {
            let body = ok_body(self.get(path_and_query).await?, path_and_query).await?;
            serde_json::from_slice::<T>(&body).with_context(|| format!("unexpected response from Docker for {path_and_query}"))
        };
        tokio::time::timeout(JSON_TIMEOUT, fut)
            .await
            .map_err(|_| anyhow!("Docker did not answer {path_and_query} within {JSON_TIMEOUT:?}"))?
    }

    /// GET a streaming endpoint (logs). Fails on a non-2xx status.
    pub async fn get_stream(&self, path_and_query: &str) -> Result<Incoming> {
        let res = self.get(path_and_query).await?;
        if !res.status().is_success() {
            return Err(ok_body(res, path_and_query).await.unwrap_err());
        }
        Ok(res.into_body())
    }

    /// Sends a POST with a JSON body (or none) and fails on a non-2xx status.
    /// Only `actions` calls this.
    pub async fn post(&self, path_and_query: &str, body: Option<&serde_json::Value>) -> Result<()> {
        let fut = async {
            let bytes = body.map(serde_json::to_vec).transpose()?.unwrap_or_default();
            ok_body(self.send(Method::POST, path_and_query, Some(Bytes::from(bytes))).await?, path_and_query).await.map(drop)
        };
        tokio::time::timeout(POST_TIMEOUT, fut).await.map_err(|_| anyhow!("Docker did not answer {path_and_query} within 2 minutes"))?
    }

    pub async fn ping(&self) -> Result<()> {
        let res = self.get("/_ping").await?;
        if res.status() != StatusCode::OK {
            bail!("Docker answered /_ping with {}", res.status());
        }
        Ok(())
    }

    async fn send(&self, method: Method, path_and_query: &str, body: Option<Bytes>) -> Result<Response<Incoming>> {
        let request = || {
            let mut b = Request::builder()
                .method(method.clone())
                .uri(path_and_query)
                .header(HOST, "docker")
                .header(USER_AGENT, concat!("stackline/", env!("CARGO_PKG_VERSION")));
            if body.is_some() {
                b = b.header(CONTENT_TYPE, "application/json");
            }
            b.body(Full::new(body.clone().unwrap_or_default()))
        };
        if let Some(mut sender) = self.pool.take() {
            match sender.send_request(request()?).await {
                Ok(res) => {
                    self.pool.give_back_when_done(sender);
                    return Ok(res);
                }
                // The other end closed the idle connection. Only a read is
                // safe to repeat: a change may have been made already.
                Err(e) if method != Method::GET => return Err(e).context("Docker request failed"),
                Err(e) => tracing::debug!("a reused Docker connection failed, opening a new one: {e}"),
            }
        }
        let mut sender = self.connect().await?;
        let res = sender.send_request(request()?).await.context("Docker request failed")?;
        self.pool.give_back_when_done(sender);
        Ok(res)
    }

    async fn connect(&self) -> Result<Sender> {
        let stream = self.endpoint.connect().await.with_context(|| format!("could not reach Docker at {}", self.endpoint.describe()))?;
        let (sender, conn) =
            hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.context("HTTP handshake with Docker failed")?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        Ok(sender)
    }

    /// How many connections wait for reuse.
    pub fn idle_connections(&self) -> usize {
        self.pool.idle.lock().unwrap().len()
    }
}

/// Reads the whole body and turns a non-2xx status into an error with Docker's message.
async fn ok_body(res: Response<Incoming>, path: &str) -> Result<Bytes> {
    let status = res.status();
    let body = res.into_body().collect().await?.to_bytes();
    if !status.is_success() {
        return Err(api_error(status, &body, path));
    }
    Ok(body)
}

/// Open HTTP/1.1 connections waiting for their next request.
#[derive(Default, Debug)]
struct Pool {
    idle: Mutex<Vec<(Sender, Instant)>>,
}

impl Pool {
    /// A connection that is ready for a request, if one waits.
    fn take(&self) -> Option<Sender> {
        let mut idle = self.idle.lock().unwrap();
        idle.retain(|(s, since)| !s.is_closed() && since.elapsed() < IDLE_FOR);
        idle.pop().map(|(s, _)| s)
    }

    /// Puts the connection back once the response body has been read to the
    /// end. A body dropped halfway closes the connection, which is then not
    /// reused.
    fn give_back_when_done(self: &Arc<Self>, mut sender: Sender) {
        let pool = Arc::downgrade(self);
        tokio::spawn(async move {
            if sender.ready().await.is_ok()
                && let Some(pool) = pool.upgrade()
            {
                let mut idle = pool.idle.lock().unwrap();
                if idle.len() < IDLE_MAX {
                    idle.push((sender, Instant::now()));
                }
            }
        });
    }
}

fn api_error(status: StatusCode, body: &[u8], path: &str) -> anyhow::Error {
    let msg = serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("message").and_then(|m| m.as_str()).map(str::to_string))
        .unwrap_or_else(|| String::from_utf8_lossy(body).trim().to_string());
    anyhow!("Docker returned {status} for {path}: {msg}")
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// A Docker stand-in on a TCP port that counts the connections it accepts.
    /// It answers `/stream` with a body that never ends, like a followed log,
    /// and every other path with a small JSON body, keeping the connection open.
    async fn fake_docker() -> (String, Arc<AtomicUsize>) {
        use futures_util::StreamExt as _;
        use http_body_util::StreamBody;
        use http_body_util::combinators::BoxBody;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let accepted = Arc::new(AtomicUsize::new(0));
        let count = accepted.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                count.fetch_add(1, Ordering::SeqCst);
                tokio::spawn(async move {
                    let svc = hyper::service::service_fn(|req: Request<Incoming>| async move {
                        let body: BoxBody<Bytes, std::convert::Infallible> = if req.uri().path() == "/stream" {
                            let first = futures_util::stream::once(async { Ok(hyper::body::Frame::data(Bytes::from_static(b"line\n"))) });
                            BodyExt::boxed(StreamBody::new(first.chain(futures_util::stream::pending())))
                        } else {
                            BodyExt::boxed(Full::new(Bytes::from(format!("{{\"path\":\"{}\"}}", req.uri().path()))))
                        };
                        Ok::<_, std::convert::Infallible>(Response::new(body))
                    });
                    let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream), svc).await;
                });
            }
        });
        (addr, accepted)
    }

    async fn settle(client: &DockerClient, idle: usize) {
        for _ in 0..100 {
            if client.idle_connections() == idle {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("expected {idle} idle connections, found {}", client.idle_connections());
    }

    #[tokio::test]
    async fn connections_are_reused_once_a_response_is_read() {
        let (addr, accepted) = fake_docker().await;
        let client = DockerClient::new(Endpoint::Tcp(addr));
        for path in ["/info", "/version", "/nodes", "/services"] {
            let v: serde_json::Value = client.get_json(path).await.unwrap();
            assert_eq!(v["path"], path);
            // The connection goes back to the pool in the background.
            settle(&client, 1).await;
        }
        assert_eq!(accepted.load(Ordering::SeqCst), 1, "four requests in a row share one connection");
    }

    #[tokio::test]
    async fn a_connection_that_still_streams_is_not_shared() {
        let (addr, accepted) = fake_docker().await;
        let client = DockerClient::new(Endpoint::Tcp(addr));
        let logs = client.get_stream("/stream").await.unwrap();
        let events = client.get_stream("/stream").await.unwrap();
        let _: serde_json::Value = client.get_json("/info").await.unwrap();
        assert_eq!(accepted.load(Ordering::SeqCst), 3, "each open stream holds its own connection");
        settle(&client, 1).await;

        // A stream given up halfway closes its connection instead of returning it.
        drop(logs);
        tokio::time::sleep(Duration::from_millis(50)).await;
        let _: serde_json::Value = client.get_json("/version").await.unwrap();
        assert_eq!(accepted.load(Ordering::SeqCst), 3, "the finished connection was reused");
        settle(&client, 1).await;
        drop(events);
    }
}
