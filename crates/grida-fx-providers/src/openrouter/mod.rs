//! OpenRouter: images, structured output, agent turns, music, and video jobs
//! (src/openrouter/README.md; spec/capabilities.md).
//!
//! Credential `authorization: Bearer <OPENROUTER_API_KEY>`; base `OPENROUTER_BASE_URL`, default
//! `https://openrouter.ai/api/v1`. Requests with a body use JSON (pictures as data URLs).
//! Costs come from `usage` ([`usage_cost`]: `usage.cost`, plus the upstream inference on the
//! user's own provider key), the last SSE `usage` for music and the completed status for video.
//! Synchronous status classes are src/openrouter/README.md's table, implemented once in
//! [`classify`]; shared helpers also cover the contract check
//! (`serves`, `not_served`: the engine's, [`crate::checks`], made again for a direct caller), the
//! request-body cap ([`crate::wire::body_exceeds`]) and request ids
//! in reasons (`with_request_id`).

pub mod agent;
pub mod generic_image;
pub mod image;
pub mod music;
pub mod structured;
pub mod video;

use crate::adapter::{Adapter, CallRequest, Sent};
use crate::keys::KeyName;
use crate::registry::Adapters;
use crate::setup::{Client, Setup};
use crate::transport::{HttpResponse, Phase, TransportError, TransportErrorKind};
use grida_fx_core::money::Usd;
use serde_json::Value;
use std::sync::Arc;

/// The largest request body OpenRouter is sent; a bigger one is refused before sending.
pub const MAX_REQUEST_BYTES: usize = 200 * 1024 * 1024;

/// The response cap of a chat completion.
pub const MAX_CHAT_RESPONSE_BYTES: u64 = 16 * 1024 * 1024;

/// The refusal of a request body over [`MAX_REQUEST_BYTES`].
pub const BODY_TOO_LARGE: &str = "request body exceeds 200 MiB";

/// The shared client.
pub fn client(setup: &Setup) -> Client {
    setup.client(KeyName::OpenRouter)
}

/// How an exchange that is not a 2xx becomes a [`Sent`] (spec/adapters.md §3.2 and the
/// statuses of src/openrouter/README.md); `label` is the capability's (`OpenRouter image
/// generation`, …). A 2xx comes back as `Ok` for the adapter to parse. Shared by the five adapters,
/// so they classify alike. A request the transport refused itself (the network turned off, a URL it
/// cannot use) is `Refused`: nothing left, so resending cannot help.
#[allow(clippy::result_large_err)] // `Sent` is what every caller returns at once
pub fn classify(
    client: &Client,
    label: &str,
    call: &CallRequest,
    exchange: Result<HttpResponse, TransportError>,
) -> Result<HttpResponse, Sent> {
    let response = match exchange {
        Ok(response) => response,
        Err(error) => {
            let reason = match error.phase {
                Phase::NotSent => format!("{label} was not sent: {}", error.reason),
                Phase::AfterSend => format!("{label} failed: {}", error.reason),
            };
            let reason = client.reason(&reason);
            let sent = match error.phase {
                Phase::NotSent if error.kind == TransportErrorKind::Refused => {
                    Sent::Refused { reason }
                }
                Phase::NotSent => Sent::not_received(reason),
                Phase::AfterSend => Sent::Failed {
                    reason,
                    cost: None,
                    retryable: true,
                },
            };
            return Err(sent.with_diagnostic(crate::wire::transport_diagnostic(&error)));
        }
    };
    let status = response.status;
    if response.is_success() {
        return Ok(response);
    }
    let envelope = crate::wire::error_envelope(&response.body).is_some();
    let diagnostic = crate::wire::http_diagnostic(call, &response, &client.redactor);
    let reason = crate::wire::diagnosed_http_reason(label, status, &diagnostic);
    let sent = match status {
        429 => {
            let mut reason = format!("{label} was rate limited (HTTP 429)");
            if let Some(after) = response
                .header("retry-after")
                .filter(|v| SAFE_NUMBER.is_match(v))
            {
                reason.push_str(&format!("; retry-after {after}"));
            }
            Sent::NotReceived {
                reason,
                retry_after: crate::adapter::retry_after(&response),
            }
        }
        // OpenRouter's 408 means the request timed out there: it arrived, and the work may be
        // done (src/openrouter/README.md).
        408 => Sent::Failed {
            reason,
            cost: None,
            retryable: true,
        },
        503 if envelope => Sent::NotReceived {
            reason,
            retry_after: crate::adapter::retry_after(&response),
        },
        300..=399 => Sent::Failed {
            reason: format!("{label} was redirected (HTTP {status}); check OPENROUTER_BASE_URL"),
            cost: None,
            retryable: false,
        },
        400..=499 => Sent::Failed {
            reason,
            cost: envelope.then_some(Usd::ZERO),
            retryable: false,
        },
        _ => Sent::Failed {
            reason,
            cost: None,
            retryable: true,
        },
    };
    let sent = match sent {
        Sent::NotReceived {
            reason,
            retry_after,
        } => Sent::NotReceived {
            reason: client.reason(&reason),
            retry_after,
        },
        Sent::Failed {
            reason,
            cost,
            retryable,
        } => Sent::Failed {
            reason: client.reason(&reason),
            cost,
            retryable,
        },
        other => other,
    };
    Err(sent.with_diagnostic(diagnostic))
}

/// The cost a response's `usage` reports (src/openrouter/README.md, "Cost"): `usage.cost`, rounded
/// up (spec/adapters.md §5). On a request that ran on the user's own provider key (BYOK: `is_byok`
/// is true, or `cost_details.upstream_inference_cost` is given), `cost` is only OpenRouter's fee
/// and the upstream provider bills the inference to the user's own account, so the cost is `cost`
/// plus `upstream_inference_cost`, each rounded up. `None` when `cost` is missing or not a cost,
/// and when a BYOK request's upstream cost is missing or not a cost: the engine then charges the
/// whole hold, never less than the call may have cost.
pub fn usage_cost(usage: Option<&Value>) -> Option<Usd> {
    let usage = usage?.as_object()?;
    let cost = crate::wire::usd_ceil(usage.get("cost")?)?;
    let upstream = usage
        .get("cost_details")
        .and_then(|details| details.get("upstream_inference_cost"))
        .filter(|value| !value.is_null());
    let byok = usage.get("is_byok") == Some(&Value::Bool(true));
    match upstream {
        Some(upstream) => Some(cost + crate::wire::usd_ceil(upstream)?),
        None if byok => None,
        None => Some(cost),
    }
}

static SAFE_NUMBER: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"^[0-9]{1,6}(?:\.[0-9]{1,3})?$").expect("a valid pattern")
});

/// `<route> is not a <capability> route this adapter serves` (spec/adapters.md §4 step 1).
pub(crate) fn not_served(call: &CallRequest) -> String {
    crate::checks::not_served(&call.route)
}

/// Whether a route contract is one the adapter `adapter` serves (spec/adapters.md §4 step 1): the
/// engine's check, which each adapter makes again for a direct caller.
pub(crate) use crate::checks::serves;

/// The reason with ` (request <id>)` when the response carries a safe request id.
pub(crate) use crate::wire::with_request_id;

/// Registers the OpenRouter adapters (spec/providers.md §2).
pub fn register(adapters: &mut Adapters, setup: &Setup) {
    let client = client(setup);
    let generic = Arc::new(generic_image::OpenRouterGenericImages::new(client.clone()));
    let images = Arc::new(image::OpenRouterImages::new(client.clone()));
    let discovered = Arc::new(generic_image::OpenRouterGenericImages::discovered(
        client.clone(),
    ));
    for capability in ["image.generate", "image.edit"] {
        adapters.register(capability, "openrouter", Adapter::Request(generic.clone()));
        adapters.register_named(capability, "openrouter", Adapter::Request(images.clone()));
        adapters.register_named(
            capability,
            "openrouter",
            Adapter::Request(discovered.clone()),
        );
    }
    adapters.register(
        "structured.generate",
        "openrouter",
        Adapter::Request(Arc::new(structured::OpenRouterStructured::new(
            client.clone(),
        ))),
    );
    adapters.register(
        "agent.turn",
        "openrouter",
        Adapter::Request(Arc::new(agent::OpenRouterAgent::new(client.clone()))),
    );
    adapters.register(
        "music.generate",
        "openrouter",
        Adapter::Request(Arc::new(music::OpenRouterMusic::new(client.clone()))),
    );
    adapters.register_named(
        "video.generate",
        "openrouter",
        Adapter::Job(Arc::new(video::OpenRouterVideo::new(
            client,
            Arc::clone(&setup.clock),
        ))),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::SystemClock;
    use crate::keys::Keys;
    use crate::testing::CallBuilder;
    use crate::transport::TransportErrorKind;
    use crate::transport::replay::NoNetwork;
    use serde_json::json;

    fn client() -> Client {
        let setup = Setup::new(
            Arc::new(NoNetwork),
            Keys::from_pairs(&[(KeyName::OpenRouter, "or-secret")]),
            Arc::new(SystemClock::new()),
        );
        super::client(&setup)
    }

    #[allow(clippy::result_large_err)] // Tests compare the adapter outcome directly.
    fn classify_case(
        client: &Client,
        label: &str,
        exchange: Result<HttpResponse, TransportError>,
    ) -> Result<HttpResponse, Sent> {
        let call = CallBuilder::new("image.generate", "acme/image-a@openrouter").build();
        super::classify(client, label, &call, exchange).map_err(|sent| sent.into_report().0)
    }

    fn sent(status: u16, body: serde_json::Value) -> Sent {
        classify_case(
            &client(),
            "OpenRouter image generation",
            Ok(HttpResponse::json(status, &body)),
        )
        .unwrap_err()
    }

    #[test]
    fn statuses_classify_per_the_table() {
        let envelope = json!({"error": {"code": 400, "message": "bad or-secret"}});
        assert!(matches!(sent(429, json!({})), Sent::NotReceived { .. }));
        for body in [
            json!({}),
            json!({"error": {"code": 408, "message": "timed out"}}),
        ] {
            assert!(
                matches!(
                    sent(408, body.clone()),
                    Sent::Failed {
                        cost: None,
                        retryable: true,
                        ..
                    }
                ),
                "{body}"
            );
        }
        assert!(matches!(
            sent(503, envelope.clone()),
            Sent::NotReceived { .. }
        ));
        assert!(matches!(
            sent(503, json!("x")),
            Sent::Failed {
                cost: None,
                retryable: true,
                ..
            }
        ));
        for status in [400, 401, 402, 403, 404, 413, 422] {
            assert!(
                matches!(
                    sent(status, envelope.clone()),
                    Sent::Failed {
                        cost: Some(Usd::ZERO),
                        retryable: false,
                        ..
                    }
                ),
                "{status}"
            );
        }
        assert!(matches!(
            sent(400, json!("x")),
            Sent::Failed {
                cost: None,
                retryable: false,
                ..
            }
        ));
        for status in [500, 502, 504, 520] {
            assert!(matches!(
                sent(status, json!({})),
                Sent::Failed {
                    cost: None,
                    retryable: true,
                    ..
                }
            ));
        }
        assert!(matches!(
            sent(302, json!({})),
            Sent::Failed {
                cost: None,
                retryable: false,
                ..
            }
        ));
        let Sent::Failed { reason, .. } = sent(401, envelope) else {
            unreachable!()
        };
        assert_eq!(
            reason,
            "OpenRouter image generation returned HTTP 401: code=400"
        );
        assert!(classify_case(&client(), "X", Ok(HttpResponse::new(200, b"{}".to_vec()))).is_ok());
    }

    #[test]
    fn transport_phases_classify() {
        let not_sent = classify_case(
            &client(),
            "X",
            Err(TransportError::not_sent(
                TransportErrorKind::Connect,
                "connection refused",
            )),
        )
        .unwrap_err();
        assert!(matches!(not_sent, Sent::NotReceived { .. }));
        let refused = classify_case(
            &client(),
            "X",
            Err(TransportError::not_sent(
                TransportErrorKind::Refused,
                "the network is off",
            )),
        )
        .unwrap_err();
        assert_eq!(
            refused,
            Sent::Refused {
                reason: "X was not sent: the network is off".into()
            }
        );
        let after = classify_case(
            &client(),
            "X",
            Err(TransportError::after_send(
                TransportErrorKind::Other,
                "reset",
            )),
        )
        .unwrap_err();
        assert!(matches!(
            after,
            Sent::Failed {
                cost: None,
                retryable: true,
                ..
            }
        ));
    }

    #[test]
    fn a_rate_limit_names_its_wait() {
        let response = HttpResponse::new(429, Vec::new()).with_header("Retry-After", "20");
        let Sent::NotReceived {
            reason,
            retry_after,
        } = classify_case(&client(), "X", Ok(response)).unwrap_err()
        else {
            unreachable!()
        };
        assert_eq!(reason, "X was rate limited (HTTP 429); retry-after 20");
        assert_eq!(retry_after, Some(std::time::Duration::from_secs(20)));
    }

    /// classify C2: on the user's own provider key, `usage.cost` is OpenRouter's fee only; the
    /// upstream inference is billed to the user's account and counts too.
    #[test]
    fn a_byok_cost_includes_the_upstream_inference() {
        let cost = |usage: Value| usage_cost(Some(&usage));
        assert_eq!(cost(json!({"cost": 0.05})), Some(Usd(50_000)));
        assert_eq!(
            cost(
                json!({"cost": 0.05, "is_byok": false, "cost_details": {"upstream_inference_cost": null}})
            ),
            Some(Usd(50_000))
        );
        assert_eq!(
            cost(json!({"cost": 0.05, "cost_details": {"upstream_inference_cost": 0}})),
            Some(Usd(50_000)),
            "a request on OpenRouter's own key reports 0 upstream"
        );
        assert_eq!(
            cost(
                json!({"cost": 0, "is_byok": true, "cost_details": {"upstream_inference_cost": 0.05}})
            ),
            Some(Usd(50_000))
        );
        assert_eq!(
            cost(json!({"cost": 0.0025, "is_byok": true,
                        "cost_details": {"upstream_inference_cost": 0.0500001}})),
            Some(Usd(52_501)),
            "each part rounded up, then added"
        );
        assert_eq!(
            cost(json!({"cost": 0, "cost_details": {"upstream_inference_cost": 0.05}})),
            Some(Usd(50_000)),
            "an upstream cost counts without is_byok"
        );
        for unknown in [
            json!({"cost": 0.0025, "is_byok": true}),
            json!({"cost": 0.0025, "is_byok": true, "cost_details": {}}),
            json!({"cost": 0.0025, "is_byok": true, "cost_details": {"upstream_inference_cost": null}}),
            json!({"cost": 0.0025, "cost_details": {"upstream_inference_cost": "0.05"}}),
            json!({"cost": 0.0025, "cost_details": {"upstream_inference_cost": -1}}),
            json!({"is_byok": true, "cost_details": {"upstream_inference_cost": 0.05}}),
            json!({"cost": null}),
            json!("0.05"),
        ] {
            assert_eq!(cost(unknown.clone()), None, "{unknown}");
        }
        assert_eq!(usage_cost(None), None);
    }

    #[test]
    fn contract_members_are_checked_when_present() {
        let three = |v: &Value| v == &json!("3");
        let adapter = "fx-openrouter-image-v1";
        for contract in [
            json!({"adapter": adapter, "adapter_behavior": "3", "route_id": "x"}),
            json!({"adapter": adapter}),
            json!({"adapter_behavior": "3"}),
            json!({"adapter": null, "adapter_behavior": null}),
            json!({}),
            json!(null),
        ] {
            assert!(serves(&contract, adapter, three), "{contract}");
        }
        for contract in [
            json!({"adapter": adapter, "adapter_behavior": 3}),
            json!({"adapter": "acme-openrouter-image-v1", "adapter_behavior": "3"}),
            json!({"adapter": 1}),
            json!([]),
            json!("fx-openrouter-image-v1"),
        ] {
            assert!(!serves(&contract, adapter, three), "{contract}");
        }
    }
}
