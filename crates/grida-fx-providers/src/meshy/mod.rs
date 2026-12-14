//! Meshy v2 jobs for image-driven meshes and character rigs.

pub mod mesh;
pub mod rig;

use crate::adapter::{Adapter, Answer, CallRequest, Collected, Identity, Submitted, retry_after};
use crate::clock::Clock;
use crate::keys::KeyName;
use crate::registry::Adapters;
use crate::setup::{Client, Setup};
use crate::transport::{HttpRequest, Lane, Method, Phase, TransportErrorKind};
use crate::wire;
use grida_fx_core::money::Usd;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

const POLL: Duration = Duration::from_secs(5);
const COLLECT_DEADLINE: Duration = Duration::from_secs(1200);
const READ_DEADLINE: Duration = Duration::from_secs(60);
const MAX_MODEL_BYTES: u64 = 400_000_000;

#[derive(Clone)]
struct MeshyApi {
    client: Client,
    clock: Arc<dyn Clock>,
}

/// Register the two long-job adapters for Meshy.
pub fn register(adapters: &mut Adapters, setup: &Setup) {
    let api = MeshyApi {
        client: setup.client(KeyName::Meshy),
        clock: Arc::clone(&setup.clock),
    };
    adapters.register(
        "mesh.generate",
        "meshy",
        Adapter::Job(Arc::new(mesh::MeshyMesh(api.clone()))),
    );
    adapters.register(
        "mesh.rig",
        "meshy",
        Adapter::Job(Arc::new(rig::MeshyRig(api))),
    );
}

fn check(call: &CallRequest, capability: &str, identity: &Identity) -> Result<(), String> {
    if call.route.capability != capability || call.route.provider != "meshy" {
        return Err(format!(
            "{} is not a Meshy {capability} route",
            call.route.id()
        ));
    }
    crate::checks::contract(&call.route, identity)?;
    crate::capabilities::check_request(capability, &call.request)
}

fn task_id(value: &Value) -> Option<&str> {
    value.as_str().filter(|id| {
        !id.is_empty()
            && id.len() <= 96
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    })
}

fn data_uri(
    call: &CallRequest,
    input: &Value,
    what: &str,
    kinds: &[&str],
    limit: u64,
) -> Result<String, String> {
    let file = wire::request_file(call, input, what)?;
    if !kinds.contains(&file.kind.as_str()) {
        return Err(format!("Meshy does not accept {} for {what}", file.kind));
    }
    let size = std::fs::metadata(&file.path)
        .map_err(|_| format!("{what} has no bytes to send"))?
        .len();
    if size > limit {
        return Err(format!(
            "{what} exceeds Meshy's {} MB limit",
            limit / 1_000_000
        ));
    }
    let bytes = wire::read_file(file, what)?;
    Ok(wire::data_url(&file.kind, &bytes))
}

impl MeshyApi {
    fn refused(&self, reason: &str) -> Submitted {
        Submitted::Refused {
            reason: self.client.reason(reason),
        }
    }

    async fn submit(
        &self,
        body: impl FnOnce() -> Result<(&'static str, Value), String>,
    ) -> Submitted {
        let credential = match self.client.credential() {
            Ok(credential) => credential,
            Err(reason) => return self.refused(&reason),
        };
        let (path, body) = match body() {
            Ok(body) => body,
            Err(reason) => return self.refused(&reason),
        };
        let request = HttpRequest::new(Method::Post, self.client.url(path), Lane::Provider)
            .credential(credential)
            .body(crate::transport::Body::Json(body))
            .timeout(Duration::from_secs(180));
        let response = match self.client.send(request).await {
            Ok(response) => response,
            Err(error) if error.kind == TransportErrorKind::Refused => {
                return self.refused(&error.reason);
            }
            Err(error) if error.phase == Phase::NotSent => {
                return Submitted::NotReceived {
                    reason: self.client.reason(&error.reason),
                    retry_after: None,
                };
            }
            Err(error) => {
                return Submitted::Uncertain {
                    reason: self.client.reason(&error.reason),
                };
            }
        };
        let reason = format!("Meshy submission returned HTTP {}", response.status);
        match response.status {
            202 => match serde_json::from_slice::<Value>(&response.body)
                .ok()
                .as_ref()
                .and_then(|body| task_id(&body["id"]))
            {
                Some(id) => Submitted::Accepted {
                    handle: json!({"task_id": id}),
                },
                None => Submitted::Uncertain {
                    reason: "Meshy accepted the submission without a usable task ID".into(),
                },
            },
            429 => Submitted::NotReceived {
                reason,
                retry_after: retry_after(&response),
            },
            400 | 401 | 402 | 403 | 404 | 413 | 415 | 422 => Submitted::Failed {
                reason,
                cost: None,
                retryable: false,
            },
            _ => Submitted::Uncertain { reason },
        }
    }

    async fn collect(
        &self,
        handle: &Value,
        output_pointer: &str,
        kind: &str,
        data: Value,
    ) -> Collected {
        let unreachable = |reason: &str| Collected::Unreachable {
            reason: self.client.reason(reason),
        };
        let Some(id) = task_id(&handle["task_id"]) else {
            return unreachable("the Meshy handle has no usable task ID");
        };
        let credential = match self.client.credential() {
            Ok(credential) => credential,
            Err(reason) => return unreachable(&reason),
        };
        let started = self.clock.now();
        loop {
            let remaining =
                COLLECT_DEADLINE.saturating_sub(self.clock.now().saturating_sub(started));
            if remaining.is_zero() {
                return unreachable("Meshy task did not finish before the collection deadline");
            }
            let request = HttpRequest::new(
                Method::Get,
                self.client.url(&format!("/tasks/{id}")),
                Lane::Provider,
            )
            .credential(credential.clone())
            .timeout(READ_DEADLINE.min(remaining));
            let mut delay = POLL;
            match self.client.send(request).await {
                Ok(response) => {
                    if let Some(wait) = retry_after(&response) {
                        delay = delay.max(wait);
                    }
                    match response.status {
                        200 => {
                            if let Ok(task) = serde_json::from_slice::<Value>(&response.body) {
                                if task["id"].as_str() != Some(id) {
                                    return unreachable("Meshy returned a different task");
                                }
                                match task["status"].as_str() {
                                    Some("SUCCEEDED") => {
                                        let cost = (task["consumed_credits"].as_u64() == Some(0))
                                            .then_some(Usd::ZERO);
                                        let result = match task
                                            .pointer(output_pointer)
                                            .and_then(Value::as_str)
                                        {
                                            Some(url) => self.download(url, kind).await,
                                            None => Err("Meshy did not return the requested model"),
                                        };
                                        return match result {
                                            Ok(bytes) => Collected::Answered(
                                                Answer::new(data, cost)
                                                    .with_file("model", kind, bytes),
                                            ),
                                            Err(reason) => Collected::Incomplete {
                                                reason: reason.into(),
                                                cost,
                                            },
                                        };
                                    }
                                    Some("FAILED") => {
                                        return Collected::Ended {
                                            reason: "Meshy task failed".into(),
                                            cost: Some(Usd::ZERO),
                                        };
                                    }
                                    Some("CANCELED") => {
                                        return Collected::Ended {
                                            reason: "Meshy task was canceled".into(),
                                            cost: None,
                                        };
                                    }
                                    Some("PENDING" | "IN_PROGRESS") => {}
                                    _ => {
                                        return unreachable(
                                            "Meshy returned an unknown task status",
                                        );
                                    }
                                }
                            }
                        }
                        404 => {
                            return Collected::Unavailable {
                                reason: "Meshy task was not found".into(),
                                cost: None,
                            };
                        }
                        300..=403 => {
                            return unreachable(&format!(
                                "Meshy task read returned HTTP {}",
                                response.status
                            ));
                        }
                        _ => {}
                    }
                }
                Err(error) if error.kind == TransportErrorKind::Refused => {
                    return unreachable(&error.reason);
                }
                Err(_) => {}
            }
            let remaining =
                COLLECT_DEADLINE.saturating_sub(self.clock.now().saturating_sub(started));
            self.clock.sleep(delay.min(remaining)).await;
        }
    }

    async fn download(&self, url: &str, kind: &str) -> Result<Vec<u8>, &'static str> {
        wire::result_url(url).map_err(|_| "Meshy returned an invalid model URL")?;
        let request = HttpRequest::new(Method::Get, url, Lane::Download)
            .timeout(Duration::from_secs(300))
            .max_response_bytes(MAX_MODEL_BYTES);
        let response = self
            .client
            .send(request)
            .await
            .map_err(|_| "Meshy model download failed")?;
        if response.status != 200 {
            return Err("Meshy model download failed");
        }
        if wire::sniff_model(&response.body) != Some(kind) {
            return Err("Meshy model download has the wrong file format");
        }
        Ok(response.body)
    }
}
