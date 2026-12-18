//! Text-to-video as an OpenRouter long job (src/openrouter/README.md).

use crate::BoxFuture;
use crate::adapter::{Answer, CallRequest, Collected, Identity, LongJob, Submitted, retry_after};
use crate::checks::{self, ClipFacts};
use crate::clock::Clock;
use crate::setup::Client;
use crate::transport::{
    Body, ExchangeStage, HttpRequest, HttpResponse, Lane, Method, Phase, TransportErrorKind,
};
use crate::wire;
use grida_fx_core::money::Usd;
use grida_fx_core::routes::openrouter_video_prompt;
use grida_fx_protocol::{AdapterDiagnostic, DiagnosticPhase, DiagnosticSource};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};

pub const ADAPTER: &str = "openrouter-video";
pub const IDENTITY: Identity = Identity {
    adapter: ADAPTER,
    behavior: "1",
};

const SUBMIT: &str = "OpenRouter video submission";
const STATUS: &str = "OpenRouter video job";
const CONTENT: &str = "OpenRouter video content";
const READ_TIMEOUT: Duration = Duration::from_secs(60);
const COLLECT_TIMEOUT: Duration = Duration::from_secs(300);
const POLL: Duration = Duration::from_secs(10);
const JSON_BYTES: u64 = 1024 * 1024;
const VIDEO_BYTES: u64 = 512 * 1024 * 1024;

pub struct OpenRouterVideo {
    client: Client,
    clock: Arc<dyn Clock>,
}

impl OpenRouterVideo {
    pub fn new(client: Client, clock: Arc<dyn Clock>) -> Self {
        Self { client, clock }
    }

    fn prepare_submit(&self, call: &CallRequest) -> Result<HttpRequest, String> {
        contract(call)?;
        checks::request_on_route(call)?;
        let request = HttpRequest::new(Method::Post, self.client.url("videos"), Lane::Provider)
            .timeout(READ_TIMEOUT)
            .max_response_bytes(JSON_BYTES)
            .with_call(call, ExchangeStage::Submit);
        let request = self.client.authenticate(request)?;
        wire::no_provider_options(call, "OpenRouter text-to-video")?;
        if ["first_frame", "last_frame"]
            .iter()
            .any(|field| !wire::is_absent(call.request.get(field)))
        {
            return Err("OpenRouter text-to-video takes no reference frames".into());
        }
        let prompt =
            openrouter_video_prompt(&call.request["prompt"]).map_err(|error| error.to_string())?;
        let seconds = value(call, "duration")
            .and_then(whole_seconds)
            .ok_or_else(|| {
                "OpenRouter video duration must be a positive whole number of seconds".to_string()
            })?;
        let resolution = value(call, "resolution")
            .and_then(Value::as_str)
            .ok_or_else(|| "OpenRouter video needs a resolution or a route default".to_string())?;
        let aspect_ratio = value(call, "aspect_ratio")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                "OpenRouter video needs an aspect ratio or a route default".to_string()
            })?;
        let body = json!({
            "model": call.route.model,
            "prompt": prompt,
            "duration": seconds,
            "resolution": resolution,
            "aspect_ratio": aspect_ratio,
        });
        if wire::body_exceeds(&body, crate::openrouter::MAX_REQUEST_BYTES) {
            return Err(crate::openrouter::BODY_TOO_LARGE.into());
        }
        Ok(request.body(Body::Json(body)))
    }

    async fn submit_once(&self, call: &CallRequest) -> Submitted {
        let request = match self.prepare_submit(call) {
            Ok(request) => request,
            Err(reason) => {
                return Submitted::Refused {
                    reason: self.client.reason(&reason),
                };
            }
        };
        let response = match self.client.send(request).await {
            Ok(response) => response,
            Err(error) => {
                let reason = self.client.reason(&format!("{SUBMIT}: {}", error.reason));
                let outcome = match (error.phase, error.kind) {
                    (Phase::NotSent, TransportErrorKind::Refused) => Submitted::Refused { reason },
                    (Phase::NotSent, _) => Submitted::NotReceived {
                        reason,
                        retry_after: None,
                    },
                    (Phase::AfterSend, _) => Submitted::Uncertain { reason },
                };
                let mut diagnostic = wire::transport_diagnostic(&error);
                diagnostic.phase = DiagnosticPhase::Submit;
                return outcome.with_diagnostic(diagnostic);
            }
        };
        if response.is_success() {
            if let Ok(job) = wire::json_object(&response.body, SUBMIT)
                && let Some(id) = valid_id(job.get("id"))
                && self.client.redactor.redact(id) == id
                && !crate::diagnostic::identifier_echoes_input(call, id)
            {
                return Submitted::Accepted {
                    handle: json!({"id": id}),
                };
            }
            return Submitted::Uncertain {
                reason: format!("{SUBMIT} did not return an accepted job id"),
            };
        }
        let diagnostic = http_status(response.status, DiagnosticPhase::Submit);
        let reason = wire::status_reason(SUBMIT, response.status, None);
        let outcome = match response.status {
            429 => Submitted::NotReceived {
                reason,
                retry_after: retry_after(&response),
            },
            400..=499 if response.status != 408 => Submitted::Failed {
                reason,
                cost: wire::error_envelope(&response.body)
                    .is_some()
                    .then_some(Usd::ZERO),
                retryable: false,
            },
            _ => Submitted::Uncertain { reason },
        };
        outcome.with_diagnostic(diagnostic)
    }

    async fn collect_accepted(&self, call: &CallRequest, handle: &Value) -> Collected {
        if let Err(reason) = contract(call) {
            return unreachable(&self.client.reason(&reason));
        }
        let Some(id) = valid_id(handle.get("id")) else {
            return unreachable("OpenRouter video receipt has no valid job id");
        };
        let path = format!("videos/{id}");
        let deadline = self.clock.now() + COLLECT_TIMEOUT;
        loop {
            let remaining = deadline.saturating_sub(self.clock.now());
            if remaining.is_zero() {
                return unreachable("OpenRouter has not finished the video job yet");
            }
            match self.read(call, &path, JSON_BYTES, remaining).await {
                Ok(response) if response.is_success() => {
                    let job = match wire::json_object(&response.body, STATUS) {
                        Ok(job) => job,
                        Err(reason) => return unreachable(&reason),
                    };
                    if valid_id(job.get("id")) != Some(id) {
                        return unreachable("OpenRouter returned a different video job id");
                    }
                    let cost = super::usage_cost(job.get("usage"));
                    match job.get("status").and_then(Value::as_str) {
                        Some("completed") => {
                            return self.content(call, &path, deadline, cost).await;
                        }
                        Some("failed" | "cancelled") => {
                            return Collected::Ended {
                                reason: "OpenRouter ended the video job".into(),
                                cost,
                            };
                        }
                        Some("expired") => {
                            return Collected::Unavailable {
                                reason: "OpenRouter's video job expired".into(),
                                cost,
                            };
                        }
                        Some("pending" | "in_progress") => {}
                        _ => return unreachable("OpenRouter returned an unknown video job status"),
                    }
                }
                Ok(response) if matches!(response.status, 408 | 429 | 500..=599) => {}
                Ok(response) => {
                    let diagnostic = http_status(response.status, DiagnosticPhase::Poll);
                    let reason = wire::status_reason(STATUS, response.status, None);
                    return unreachable(&reason).with_diagnostic(diagnostic);
                }
                Err(error) if error.kind != TransportErrorKind::Refused => {}
                Err(error) => return unreachable(&self.client.reason(&error.reason)),
            }
            self.clock
                .sleep(POLL.min(deadline.saturating_sub(self.clock.now())))
                .await;
        }
    }

    async fn read(
        &self,
        call: &CallRequest,
        path: &str,
        max_bytes: u64,
        remaining: Duration,
    ) -> Result<HttpResponse, crate::transport::TransportError> {
        let request = HttpRequest::new(Method::Get, self.client.url(path), Lane::Provider)
            .timeout(READ_TIMEOUT.min(remaining))
            .max_response_bytes(max_bytes)
            .with_call(call, ExchangeStage::Collect);
        let request = self.client.authenticate(request).map_err(|reason| {
            crate::transport::TransportError::not_sent(TransportErrorKind::Refused, reason)
        })?;
        self.client.send(request).await
    }

    async fn content(
        &self,
        call: &CallRequest,
        path: &str,
        deadline: Duration,
        cost: Option<Usd>,
    ) -> Collected {
        let incomplete = |reason: &str| Collected::Incomplete {
            reason: self.client.reason(reason),
            cost,
        };
        let remaining = deadline.saturating_sub(self.clock.now());
        if remaining.is_zero() {
            return incomplete("OpenRouter video content exceeded the collection deadline");
        }
        let path = format!("{path}/content?index=0");
        let response = match self.read(call, &path, VIDEO_BYTES, remaining).await {
            Ok(response) if response.is_success() => response,
            Ok(response) => {
                let diagnostic = http_status(response.status, DiagnosticPhase::Download);
                let reason = wire::status_reason(CONTENT, response.status, None);
                return incomplete(&reason).with_diagnostic(diagnostic);
            }
            Err(error) => return incomplete(&error.reason),
        };
        if response.body.len() as u64 > VIDEO_BYTES {
            return incomplete("OpenRouter video content exceeded the response limit");
        }
        match checked_clip(call, &response.body) {
            Ok(facts) => Collected::Answered(
                Answer::new(json!({"facts": facts.to_json()}), cost).with_file(
                    "video",
                    "video/mp4",
                    response.body,
                ),
            ),
            Err(reason) => incomplete(&reason),
        }
    }
}

impl LongJob for OpenRouterVideo {
    fn submit<'a>(&'a self, call: &'a CallRequest) -> BoxFuture<'a, Submitted> {
        Box::pin(self.submit_once(call))
    }

    fn collect<'a>(&'a self, call: &'a CallRequest, handle: &'a Value) -> BoxFuture<'a, Collected> {
        Box::pin(self.collect_accepted(call, handle))
    }

    fn check(&self, call: &CallRequest, answer: &Answer) -> Result<(), String> {
        let file = answer
            .files
            .get("video")
            .ok_or("the answer carries no video")?;
        checked_clip(call, &file.bytes).map(|_| ())
    }

    fn identity(&self) -> Option<Identity> {
        Some(IDENTITY)
    }

    fn check_contract(&self, call: &CallRequest) -> Result<(), String> {
        contract(call)
    }
}

fn contract(call: &CallRequest) -> Result<(), String> {
    if call.route.capability != "video.generate"
        || call.route.provider != "openrouter"
        || call.route.contract["adapter"].as_str() != Some(ADAPTER)
    {
        return Err(checks::not_served(&call.route));
    }
    checks::contract(&call.route, &IDENTITY)?;
    const MEMBERS: &[&str] = &[
        "adapter",
        "adapter_behavior",
        "provider_options",
        "video_defaults",
    ];
    if let Some(member) = call.route.contract.as_object().and_then(|contract| {
        contract
            .keys()
            .find(|member| !MEMBERS.contains(&member.as_str()))
    }) {
        return Err(format!(
            "{}: the contract takes no member {member}",
            checks::not_served(&call.route)
        ));
    }
    Ok(())
}

fn value<'a>(call: &'a CallRequest, field: &str) -> Option<&'a Value> {
    call.request
        .get(field)
        .filter(|value| !value.is_null())
        .or_else(|| call.route.contract["video_defaults"].get(field))
}

fn whole_seconds(value: &Value) -> Option<u32> {
    let seconds = value.as_f64()?;
    (seconds >= 1.0 && seconds <= f64::from(u32::MAX) && seconds.fract() == 0.0)
        .then_some(seconds as u32)
}

fn valid_id(value: Option<&Value>) -> Option<&str> {
    value?.as_str().filter(|id| {
        !id.is_empty()
            && id.len() <= 128
            && *id != "models"
            && id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    })
}

fn unreachable(reason: &str) -> Collected {
    Collected::Unreachable {
        reason: reason.into(),
    }
}

fn http_status(status: u16, phase: DiagnosticPhase) -> AdapterDiagnostic {
    // A mediated exchange keeps its credential in the host. The worker cannot safely quote
    // arbitrary provider header or body fields that might echo it.
    let mut diagnostic = AdapterDiagnostic::new(DiagnosticSource::Provider, phase);
    diagnostic.http_status = Some(status);
    diagnostic
}

fn checked_clip(call: &CallRequest, bytes: &[u8]) -> Result<ClipFacts, String> {
    if !wire::matches_signature("video/mp4", bytes) {
        return Err("OpenRouter video content is not an MP4 file".into());
    }
    let clip = ClipFacts::of_mp4(bytes)?;
    if let Some(seconds) = value(call, "duration").and_then(whole_seconds)
        && (clip.duration_seconds - f64::from(seconds)).abs() > 1.0 / clip.fps + 0.01
    {
        return Err(format!(
            "the clip runs {} s, not {seconds} s",
            clip.duration_seconds
        ));
    }
    let short_side = value(call, "resolution")
        .and_then(Value::as_str)
        .and_then(|resolution| match resolution {
            "4K" | "4k" => Some(2160),
            name => name.strip_suffix('p')?.parse::<u32>().ok(),
        });
    if short_side.is_some_and(|side| clip.width.min(clip.height) != side) {
        return Err(format!(
            "the clip is {}×{}, which does not match the requested resolution",
            clip.width, clip.height
        ));
    }
    if let Some(ratio) = value(call, "aspect_ratio").and_then(Value::as_str)
        && let Some((width, height)) = ratio.split_once(':')
        && let (Ok(width), Ok(height)) = (width.parse::<u32>(), height.parse::<u32>())
        && clip.width.cmp(&clip.height) != width.cmp(&height)
    {
        return Err(format!(
            "the clip is {}×{}, which does not match the requested {ratio} geometry",
            clip.width, clip.height
        ));
    }
    Ok(clip)
}
