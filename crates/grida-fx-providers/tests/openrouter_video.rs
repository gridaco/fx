//! OpenRouter video jobs over synthetic exchanges and a fake clock.

use grida_fx_core::money::Usd;
use grida_fx_providers::adapter::{Collected, LongJob, RouteLimits, Submitted};
use grida_fx_providers::clock::FakeClock;
use grida_fx_providers::openrouter::{client, video::OpenRouterVideo};
use grida_fx_providers::routes::default_table;
use grida_fx_providers::testing::{
    CallBuilder, TestCall, block_on, media, setup_with_clock, test_keys,
};
use grida_fx_providers::transport::replay::{Expect, NoNetwork, ReplayTransport};
use grida_fx_providers::transport::{HttpResponse, Transport, TransportError, TransportErrorKind};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};

const ROOT: &str = "https://openrouter.ai/api/v1/videos";
const JOB: &str = "https://openrouter.ai/api/v1/videos/job-1";
const CONTENT: &str = "https://openrouter.ai/api/v1/videos/job-1/content?index=0";
const KEY: &str = "Bearer test-openrouter-key";
const PROMPT: &str = "A paper kite crosses a blue sky.";
const OMNI: &str = "google/gemini-omni-1.2-flash@openrouter";

fn call(route: &str, request: Value) -> TestCall {
    let routes = default_table().unwrap();
    let route = routes.resolve("video.generate", route).unwrap();
    CallBuilder::new("video.generate", &route.id())
        .contract(route.contract.clone())
        .limits(RouteLimits::of(route))
        .request(request)
        .build()
}

fn adapter(transport: Arc<dyn Transport>, clock: Arc<FakeClock>) -> OpenRouterVideo {
    let setup = setup_with_clock(transport, test_keys(), clock.clone());
    OpenRouterVideo::new(client(&setup), clock)
}

fn post(route: &str, duration: u32) -> Expect {
    let model = route.split_once('@').unwrap().0;
    Expect::post_json(
        ROOT,
        json!({
            "model": model, "prompt": PROMPT, "duration": duration,
            "resolution": "720p", "aspect_ratio": "16:9",
        }),
    )
    .credential("authorization", KEY)
}

fn get(url: &str) -> Expect {
    Expect::get(url).credential("authorization", KEY)
}

#[test]
fn installed_bindings_submit_poll_and_return_verified_bytes() {
    for (route, seconds) in [
        ("alibaba/wan-3.0@openrouter", 5),
        (OMNI, 5),
        ("google/veo-3.1@openrouter", 8),
    ] {
        let bytes = media::mp4(1280, 720, 24, seconds * 24);
        let replay = Arc::new(ReplayTransport::new(vec![
            post(route, seconds).reply(HttpResponse::json(
                202,
                &json!({
                    "id": "job-1", "polling_url": "https://acme.invalid/ignored"
                }),
            )),
            get(JOB).reply(HttpResponse::json(
                200,
                &json!({"id": "job-1", "status": "pending"}),
            )),
            get(JOB).reply(HttpResponse::json(
                200,
                &json!({
                    "id": "job-1", "status": "completed", "usage": {"cost": 0.35},
                    "unsigned_urls": ["https://acme.invalid/ignored"]
                }),
            )),
            get(CONTENT).reply(
                HttpResponse::new(200, bytes.clone()).with_header("content-type", "video/mp4"),
            ),
        ]));
        let clock = Arc::new(FakeClock::new());
        let video = adapter(replay.clone(), clock.clone());
        let call = call(route, json!({"prompt": PROMPT}));
        let Submitted::Accepted { handle } = block_on(video.submit(&call)) else {
            panic!("{route} submission failed");
        };
        assert_eq!(handle, json!({"id": "job-1"}));
        let answer = block_on(video.collect(&call, &handle));
        let Collected::Answered(answer) = answer else {
            panic!("{route}: {answer:?}")
        };
        assert_eq!(answer.files["video"].bytes, bytes);
        assert_eq!(answer.files["video"].kind, "video/mp4");
        assert_eq!(
            answer.data["facts"],
            json!({"width": 1280, "height": 720, "duration_seconds": seconds, "fps": 24})
        );
        assert_eq!(answer.cost, Some(Usd::parse("0.35").unwrap()));
        assert_eq!(clock.sleeps(), [Duration::from_secs(10)]);
        replay.assert_done();
    }
}

#[test]
fn submission_without_confirmation_stays_uncertain() {
    let request = || post(OMNI, 3);
    for exchange in [
        request().fail(TransportError::after_send(
            TransportErrorKind::Timeout,
            "deadline passed",
        )),
        request().reply(HttpResponse::json(202, &json!({"id": "../models"}))),
        request().reply(HttpResponse::json(
            202,
            &json!({"id": "sk-or-v1-0123456789abcdef"}),
        )),
        request().reply(HttpResponse::json(
            503,
            &json!({"error": {"message": "busy"}}),
        )),
    ] {
        let replay = Arc::new(ReplayTransport::new(vec![exchange]));
        let video = adapter(replay.clone(), Arc::new(FakeClock::new()));
        let call = call(OMNI, json!({"prompt": PROMPT, "duration": 3}));
        assert!(matches!(
            block_on(video.submit(&call)).into_report().0,
            Submitted::Uncertain { .. }
        ));
        assert_eq!(replay.requests().len(), 1);
        replay.assert_done();
    }
}

#[test]
fn http_diagnostics_keep_only_status_and_phase() {
    let reply = HttpResponse::json(
        403,
        &json!({"error": {
            "code": "only-the-host-knows-this", "message": "only-the-host-knows-this",
            "param": "only-the-host-knows-this",
        }}),
    )
    .with_header("x-request-id", "only-the-host-knows-this");
    let replay = Arc::new(ReplayTransport::new(vec![
        post(OMNI, 3).reply(reply.clone()),
        get(JOB).reply(reply),
    ]));
    let video = adapter(replay.clone(), Arc::new(FakeClock::new()));
    let call = call(OMNI, json!({"prompt": PROMPT, "duration": 3}));
    let (submitted, submit_diagnostic) = block_on(video.submit(&call)).into_report();
    let (collected, collect_diagnostic) =
        block_on(video.collect(&call, &json!({"id": "job-1"}))).into_report();
    assert!(matches!(
        submitted,
        Submitted::Failed {
            cost: Some(Usd::ZERO),
            retryable: false,
            ..
        }
    ));
    assert!(matches!(collected, Collected::Unreachable { .. }));
    assert!(!format!("{submitted:?} {collected:?}").contains("only-the-host-knows-this"));
    for (diagnostic, phase) in [
        (
            submit_diagnostic,
            grida_fx_protocol::DiagnosticPhase::Submit,
        ),
        (collect_diagnostic, grida_fx_protocol::DiagnosticPhase::Poll),
    ] {
        let diagnostic = diagnostic.unwrap();
        assert_eq!(diagnostic.phase, phase);
        assert_eq!(diagnostic.http_status, Some(403));
        assert!(
            diagnostic.code.is_none()
                && diagnostic.message.is_none()
                && diagnostic.field.is_none()
                && diagnostic.request_id.is_none()
        );
    }
    replay.assert_done();
}

#[test]
fn known_complete_job_with_invalid_media_retains_its_reported_charge() {
    let replay = Arc::new(ReplayTransport::new(vec![
        get(JOB).reply(HttpResponse::json(
            200,
            &json!({
                "id": "job-1", "status": "completed", "usage": {"cost": 0.2},
            }),
        )),
        get(CONTENT).reply(HttpResponse::new(200, b"damaged")),
    ]));
    let video = adapter(replay.clone(), Arc::new(FakeClock::new()));
    let call = call(OMNI, json!({"prompt": PROMPT, "duration": 3}));
    assert_eq!(
        block_on(video.collect(&call, &json!({"id": "job-1"}))),
        Collected::Incomplete {
            reason: "OpenRouter video content is not an MP4 file".into(),
            cost: Some(Usd::parse("0.2").unwrap()),
        }
    );
    replay.assert_done();
}

#[test]
fn wrong_orientation_or_nonsquare_video_stays_collectible() {
    for (route, ratio, width, height) in [
        (OMNI, "9:16", 1280, 720),
        (OMNI, "16:9", 720, 1280),
        ("alibaba/wan-3.0@openrouter", "1:1", 1280, 720),
    ] {
        let replay = Arc::new(ReplayTransport::new(vec![
            get(JOB).reply(HttpResponse::json(
                200,
                &json!({
                    "id": "job-1", "status": "completed", "usage": {"cost": 0.2},
                }),
            )),
            get(CONTENT).reply(HttpResponse::new(200, media::mp4(width, height, 24, 72))),
        ]));
        let video = adapter(replay.clone(), Arc::new(FakeClock::new()));
        let call = call(
            route,
            json!({"prompt": PROMPT, "duration": 3, "aspect_ratio": ratio}),
        );
        assert_eq!(
            block_on(video.collect(&call, &json!({"id": "job-1"}))),
            Collected::Incomplete {
                reason: format!(
                    "the clip is {width}×{height}, which does not match the requested {ratio} geometry"
                ),
                cost: Some(Usd::parse("0.2").unwrap()),
            }
        );
        replay.assert_done();
    }
}

#[test]
fn adapter_refuses_invalid_prompts_without_network() {
    let video = adapter(Arc::new(NoNetwork), Arc::new(FakeClock::new()));
    for (prompt, reason) in [
        (
            "\n ".into(),
            "OpenRouter text-to-video requires a nonblank prompt.",
        ),
        (
            "é".repeat(4097),
            "OpenRouter text-to-video supports prompts up to 8192 UTF-8 bytes.",
        ),
    ] {
        let call = call(OMNI, json!({"prompt": prompt}));
        assert_eq!(
            block_on(video.submit(&call)),
            Submitted::Refused {
                reason: reason.into()
            }
        );
    }
}

#[test]
fn video_cannot_forward_provider_options_or_untrusted_job_ids() {
    let video = adapter(Arc::new(NoNetwork), Arc::new(FakeClock::new()));
    let call = call(
        OMNI,
        json!({
            "prompt": PROMPT, "provider_options": {"openrouter": {"callback_url": "https://acme.invalid"}},
        }),
    );
    assert_eq!(
        block_on(video.submit(&call)),
        Submitted::Refused {
            reason: "OpenRouter text-to-video takes no provider_options".into(),
        }
    );
    assert!(matches!(
        block_on(video.collect(&call, &json!({"id": "../models"}))),
        Collected::Unreachable { .. }
    ));
}

#[test]
fn the_installed_video_bindings_validate_their_concrete_options() {
    let table = default_table().unwrap();
    for (selector, valid_durations, invalid) in [
        (
            "alibaba/wan-3.0@openrouter",
            [2, 30],
            [("duration", json!(31)), ("resolution", json!("360p"))],
        ),
        (
            OMNI,
            [3, 15],
            [("duration", json!(1)), ("aspect_ratio", json!("1:1"))],
        ),
        (
            "google/veo-3.1@openrouter",
            [4, 8],
            [("duration", json!(5)), ("resolution", json!("480p"))],
        ),
    ] {
        let route = table.resolve("video.generate", selector).unwrap();
        for duration in valid_durations {
            let inputs = json!({"prompt": PROMPT, "duration": duration, "resolution": "720p"});
            route
                .validate_video_inputs(inputs.as_object().unwrap())
                .unwrap();
        }
        for (field, value) in invalid {
            let inputs = serde_json::Map::from_iter([
                ("prompt".into(), json!(PROMPT)),
                (field.into(), value),
            ]);
            assert_eq!(
                route.validate_video_inputs(&inputs).unwrap_err().field(),
                field
            );
        }
    }
}
