//! Installed adapter exchanges on the trusted host callback connection.

use grida_fx_core::Error;
use grida_fx_core::routes::Route;
use grida_fx_core::value::{file_digest, is_digest};
use grida_fx_providers::BoxFuture;
use grida_fx_providers::transport::{
    Body, ExchangeStage, HttpRequest, HttpResponse, Lane, Phase, Transport, TransportError,
    TransportErrorKind, check_request, names_a_credential,
};
use grida_fx_runtime::engine::Cancel;
use grida_fx_runtime::host::connection::Connection;
use rustix::fs::{AtFlags, Mode, OFlags, open, openat, unlinkat};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs::File;
use std::io::{Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

const MAX_REQUEST_BYTES: usize = 256 * 1024;
const MAX_RESPONSE_BYTES: u64 = 512 * 1024 * 1024;

pub(crate) struct Peer {
    connection: Connection,
    runtime: tokio::runtime::Handle,
    directory: File,
    uid: u32,
    operation: OnceLock<Operation>,
}

struct Operation {
    id: String,
    kind: String,
    recovery: bool,
}

impl Peer {
    pub fn new(
        connection: Connection,
        runtime: tokio::runtime::Handle,
        root: &Path,
        exchange_directory: &Path,
    ) -> Result<Self, Error> {
        let unavailable =
            || Error::usage("the FX host's private exchange directory is unavailable");
        if exchange_directory == root
            || !exchange_directory.starts_with(root)
            || exchange_directory.canonicalize().ok().as_deref() != Some(exchange_directory)
        {
            return Err(unavailable());
        }
        let uid = root.metadata().map_err(|_| unavailable())?.uid();
        let directory = File::from(
            open(
                exchange_directory,
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map_err(|_| unavailable())?,
        );
        if !directory
            .metadata()
            .is_ok_and(|meta| meta.uid() == uid && meta.mode() & 0o077 == 0)
        {
            return Err(unavailable());
        }
        Ok(Self {
            connection,
            runtime,
            directory,
            uid,
            operation: OnceLock::new(),
        })
    }

    pub fn ready(&self, id: &str, kind: &str, recovery: bool) {
        let _ = self.operation.set(Operation {
            id: id.into(),
            kind: kind.into(),
            recovery,
        });
    }

    pub fn transport(self: &Arc<Self>, route: &Route, binding: String) -> Arc<dyn Transport> {
        Arc::new(HostTransport {
            peer: self.clone(),
            capability: route.capability.clone(),
            route: route.id(),
            binding,
        })
    }
}

struct HostTransport {
    peer: Arc<Peer>,
    capability: String,
    route: String,
    binding: String,
}

impl Transport for HostTransport {
    fn send<'a>(
        &'a self,
        request: HttpRequest,
    ) -> BoxFuture<'a, Result<HttpResponse, TransportError>> {
        Box::pin(self.exchange(request))
    }
}

impl HostTransport {
    async fn exchange(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        check_request(&request)?;
        let refused = || preflight("the provider exchange is outside the FX host grant");
        let operation = self.peer.operation.get().ok_or_else(refused)?;
        let call = request.exchange_call.as_ref().ok_or_else(refused)?;
        if (operation.recovery && call.stage != ExchangeStage::Collect)
            || !is_digest(&call.key)
            || !(1..=6).contains(&call.attempt)
            || request.credential.is_some()
            || request
                .headers
                .iter()
                .any(|(name, _)| names_a_credential(name))
            || (request.lane != Lane::Download && !request.host_credential)
            || request.timeout.is_zero()
            || request.max_response_bytes == 0
            || request.max_response_bytes > MAX_RESPONSE_BYTES
        {
            return Err(refused());
        }
        let id = crate::verbs::call::fresh_id()
            .map_err(|_| preflight("the FX host exchange could not be initialized"))?;
        let mut files = ExchangeFiles::new(self.peer.clone(), &id);
        let body = files.stage(request.body)?;
        let params = json!({
            "operation_id":operation.id, "operation_kind":operation.kind,
            "recovery":operation.recovery, "capability":self.capability, "route":self.route,
            "binding":self.binding, "call_key":call.key, "attempt":call.attempt,
            "stage":call.stage.as_str(), "method":request.method.as_str(), "url":request.url,
            "lane":request.lane.as_str(), "headers":request.headers,
            "authenticate":request.host_credential, "timeout_ms":request.timeout.as_millis().max(1),
            "max_response_bytes":request.max_response_bytes, "exchange_id":id, "body":body,
        });
        let answer = self.callback(params, request.timeout).await?;
        let reply: Reply = serde_json::from_value(answer).map_err(|_| unanswered())?;
        match reply {
            Reply::Error { error } => Err(error.classify()),
            Reply::Response {
                status,
                headers,
                body,
            } if (100..=599).contains(&status) => {
                let body = match body {
                    None => Vec::new(),
                    Some(body) => files.read(body, request.max_response_bytes).await?,
                };
                Ok(HttpResponse {
                    status,
                    headers,
                    body,
                })
            }
            _ => Err(unanswered()),
        }
    }

    async fn callback(
        &self,
        params: serde_json::Value,
        timeout: Duration,
    ) -> Result<serde_json::Value, TransportError> {
        let token = Cancel::new();
        let _cancel_on_drop = CancelOnDrop(token.clone());
        let connection = self.peer.connection.clone();
        let callback_timeout = timeout.saturating_add(Duration::from_secs(2));
        // Keep the callback alive after cancellation long enough to send the peer its cancel.
        let reply = self.peer.runtime.spawn(async move {
            if token.is_cancelled() {
                return Err(preflight(
                    "the FX host exchange was cancelled before sending",
                ));
            }
            let result = tokio::time::timeout(
                callback_timeout,
                connection.try_request_cancellable("host.exchange", Some(params), &token),
            )
            .await;
            match result {
                Ok(Ok(answer)) => Ok(answer),
                Ok(Err(error)) if !error.written => {
                    Err(preflight("the FX host exchange was unavailable"))
                }
                _ => Err(unanswered()),
            }
        });
        tokio::time::timeout(timeout, reply)
            .await
            .map_err(|_| {
                TransportError::after_send(
                    TransportErrorKind::Timeout,
                    "the FX host exchange reached its deadline",
                )
            })?
            .map_err(|_| unanswered())?
    }
}

struct CancelOnDrop(Cancel);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Reply {
    Error {
        error: Failure,
    },
    Response {
        status: u16,
        headers: Vec<(String, String)>,
        body: Option<Payload>,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Failure {
    phase: WirePhase,
    kind: WireKind,
    #[serde(rename = "reason")]
    _reason: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum WirePhase {
    NotSent,
    AfterSend,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum WireKind {
    Connect,
    Timeout,
    TooLarge,
    Refused,
    Other,
}

impl Failure {
    fn classify(self) -> TransportError {
        let phase = match self.phase {
            WirePhase::NotSent => Phase::NotSent,
            WirePhase::AfterSend => Phase::AfterSend,
        };
        let (kind, reason) = match (self.kind, phase) {
            (WireKind::Refused, Phase::NotSent) => (
                TransportErrorKind::Refused,
                "the FX host declined the provider exchange",
            ),
            (WireKind::Connect, Phase::NotSent) => (
                TransportErrorKind::Connect,
                "the FX host could not connect to the provider",
            ),
            (WireKind::TooLarge, Phase::AfterSend) => (
                TransportErrorKind::TooLarge,
                "the provider response exceeded the FX host exchange limit",
            ),
            (WireKind::Timeout, _) => (
                TransportErrorKind::Timeout,
                "the FX host exchange reached its deadline",
            ),
            (WireKind::Other, _) => (TransportErrorKind::Other, "the FX host exchange failed"),
            _ => return unanswered(),
        };
        TransportError {
            phase,
            kind,
            reason: reason.into(),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Payload {
    name: String,
    size: u64,
    digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    content_type: Option<String>,
}

struct ExchangeFiles {
    peer: Arc<Peer>,
    request: String,
    response: String,
    staged: bool,
}

impl ExchangeFiles {
    fn new(peer: Arc<Peer>, id: &str) -> Self {
        Self {
            peer,
            request: format!("{id}.request"),
            response: format!("{id}.response"),
            staged: false,
        }
    }

    fn stage(&mut self, body: Body) -> Result<Option<Payload>, TransportError> {
        let unavailable = || preflight("the FX host exchange body could not be staged");
        let bytes = match body {
            Body::Empty => return Ok(None),
            Body::Json(value) => serde_json::to_vec(&value).map_err(|_| unavailable())?,
            _ => return Err(preflight("the FX host exchange requires a JSON request")),
        };
        if bytes.len() > MAX_REQUEST_BYTES {
            return Err(preflight(
                "the FX host exchange body exceeds its size limit",
            ));
        }
        let fd = openat(
            &self.peer.directory,
            self.request.as_str(),
            OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )
        .map_err(|_| unavailable())?;
        self.staged = true;
        File::from(fd)
            .write_all(&bytes)
            .map_err(|_| unavailable())?;
        Ok(Some(Payload {
            name: self.request.clone(),
            size: bytes.len() as u64,
            digest: file_digest(&bytes),
            content_type: Some("application/json".into()),
        }))
    }

    async fn read(&self, payload: Payload, limit: u64) -> Result<Vec<u8>, TransportError> {
        if payload.name != self.response || !is_digest(&payload.digest) {
            return Err(unanswered());
        }
        if payload.size > limit {
            return Err(TransportError::too_large(limit));
        }
        let fd = openat(
            &self.peer.directory,
            self.response.as_str(),
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|_| unanswered())?;
        let uid = self.peer.uid;
        tokio::task::spawn_blocking(move || read_verified(File::from(fd), payload, uid))
            .await
            .map_err(|_| unanswered())?
    }
}

impl Drop for ExchangeFiles {
    fn drop(&mut self) {
        if self.staged {
            let _ = unlinkat(
                &self.peer.directory,
                self.request.as_str(),
                AtFlags::empty(),
            );
        }
        let _ = unlinkat(
            &self.peer.directory,
            self.response.as_str(),
            AtFlags::empty(),
        );
    }
}

fn read_verified(file: File, payload: Payload, uid: u32) -> Result<Vec<u8>, TransportError> {
    let metadata = file.metadata().map_err(|_| unanswered())?;
    if !metadata.is_file()
        || metadata.uid() != uid
        || metadata.mode() & 0o077 != 0
        || metadata.nlink() != 1
        || metadata.len() != payload.size
    {
        return Err(unanswered());
    }
    let mut bytes = Vec::new();
    file.take(payload.size + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| unanswered())?;
    if bytes.len() as u64 != payload.size || file_digest(&bytes) != payload.digest {
        return Err(unanswered());
    }
    Ok(bytes)
}

fn preflight(reason: &str) -> TransportError {
    TransportError::not_sent(TransportErrorKind::Refused, reason)
}

fn unanswered() -> TransportError {
    TransportError::after_send(
        TransportErrorKind::Other,
        "the FX host did not return a verified provider response",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use grida_fx_core::value::digest;
    use grida_fx_providers::transport::{ExchangeCall, Method};
    use grida_fx_runtime::host::connection::NoIncoming;
    use serde_json::Value;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, DuplexStream};

    fn peer() -> (tempfile::TempDir, Arc<Peer>, DuplexStream) {
        let root = tempfile::tempdir().unwrap();
        let canonical = root.path().canonicalize().unwrap();
        let directory = canonical.join("exchange");
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&directory)
            .unwrap();
        let (worker, host) = tokio::io::duplex(16 * 1024);
        let (read, write) = tokio::io::split(worker);
        let peer = Peer::new(
            Connection::start(read, write, Arc::new(NoIncoming)),
            tokio::runtime::Handle::current(),
            &canonical,
            &directory,
        )
        .unwrap();
        peer.ready("operation", "direct", false);
        (root, Arc::new(peer), host)
    }

    fn transport(peer: Arc<Peer>) -> HostTransport {
        HostTransport {
            peer,
            capability: "video.generate".into(),
            route: "fixture@openrouter".into(),
            binding: digest(&json!("test binding")),
        }
    }

    fn request() -> HttpRequest {
        let mut request = HttpRequest::new(
            Method::Post,
            "https://openrouter.ai/api/v1/videos",
            Lane::Provider,
        )
        .body(Body::Json(json!({"prompt":"Example"})));
        request.host_credential = true;
        request.exchange_call = Some(ExchangeCall {
            stage: ExchangeStage::Submit,
            attempt: 1,
            key: digest(&json!("test call")),
        });
        request
    }

    async fn next_request(host: &mut BufReader<DuplexStream>) -> Value {
        let mut header = String::new();
        host.read_line(&mut header).await.unwrap();
        let size: usize = header.split_once(':').unwrap().1.trim().parse().unwrap();
        header.clear();
        host.read_line(&mut header).await.unwrap();
        assert!(header.trim().is_empty());
        let mut bytes = vec![0; size];
        host.read_exact(&mut bytes).await.unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn large_host_response_is_verified_from_private_files() {
        let (root, peer, host) = peer();
        let directory = root.path().join("exchange");
        let exchange = transport(peer);
        let mut host = BufReader::new(host);
        let bytes = vec![42u8; 17 * 1024 * 1024];
        let sent = tokio::spawn(async move { exchange.send(request()).await });
        let request = next_request(&mut host).await;
        let params = &request["params"];
        assert_eq!(request["method"], "host.exchange");
        assert_eq!(params["authenticate"], true);
        assert_eq!(params["operation_id"], "operation");
        assert_eq!(params["stage"], "submit");
        assert_eq!(params["headers"], json!([]));
        let body = &params["body"];
        let staged = directory.join(body["name"].as_str().unwrap());
        let staged_bytes = std::fs::read(staged).unwrap();
        assert_eq!(body["digest"], file_digest(&staged_bytes));
        assert_eq!(staged_bytes, br#"{"prompt":"Example"}"#);
        let response_name = format!("{}.response", params["exchange_id"].as_str().unwrap());
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(directory.join(&response_name))
            .unwrap();
        file.write_all(&bytes).unwrap();
        drop(file);
        let answer = serde_json::to_vec(&json!({
            "jsonrpc":"2.0", "id":request["id"], "result":{
                "status":200, "headers":[], "body":{
                    "name":response_name, "size":bytes.len(), "digest":file_digest(&bytes)
                }
            }
        }))
        .unwrap();
        let mut frame = Vec::new();
        grida_fx_protocol::framing::write_message(&mut frame, &answer).unwrap();
        host.write_all(&frame).await.unwrap();
        assert_eq!(sent.await.unwrap().unwrap().body, bytes);
        assert_eq!(std::fs::read_dir(directory).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn lost_exchange_reply_is_possibly_sent() {
        let (_root, peer, host) = peer();
        let mut host = BufReader::new(host);
        let exchange = transport(peer);
        let sent = tokio::spawn(async move { exchange.send(request()).await });
        let _ = next_request(&mut host).await;
        drop(host);
        let failure = sent.await.unwrap().unwrap_err();
        assert_eq!(failure.phase, Phase::AfterSend);
        assert_eq!(failure.kind, TransportErrorKind::Other);
    }
}
