use grida_fx_core::money::Usd;
use grida_fx_providers::adapter::{Adapter, Collected, LongJob, Submitted};
use grida_fx_providers::clock::FakeClock;
use grida_fx_providers::keys::{KeyName, Keys};
use grida_fx_providers::live::adapters;
use grida_fx_providers::testing::{CallBuilder, TestCall, block_on, setup_with_clock};
use grida_fx_providers::transport::HttpResponse;
use grida_fx_providers::transport::replay::{Exchange, Expect, ReplayTransport};
use serde_json::{Value, json};
use std::sync::Arc;

const BASE: &str = "https://api.meshy.ai/openapi/v2";
const MODEL: &str = "https://assets.example.test/model.glb?signature=opaque";
const GLB: &[u8] = b"glTF\x02\0\0\0";

fn credential(expect: Expect) -> Expect {
    expect.credential("authorization", "Bearer test-meshy-key")
}

fn post(path: &str, body: Value, status: u16, reply: Value) -> Exchange {
    credential(Expect::post_json(format!("{BASE}/{path}"), body))
        .reply(HttpResponse::json(status, &reply))
}

fn poll(reply: Value) -> Exchange {
    credential(Expect::get(format!("{BASE}/tasks/task-1"))).reply(HttpResponse::json(200, &reply))
}

fn adapter(
    call: &TestCall,
    exchanges: Vec<Exchange>,
    keys: Keys,
) -> (Arc<dyn LongJob>, Arc<ReplayTransport>) {
    let transport = Arc::new(ReplayTransport::new(exchanges));
    let setup = setup_with_clock(transport.clone(), keys, Arc::new(FakeClock::new()));
    let registry = adapters(&setup);
    let Adapter::Job(adapter) = registry.serving(&call.route).expect("a Meshy adapter") else {
        panic!("expected a long job");
    };
    (adapter.clone(), transport)
}

fn keys() -> Keys {
    Keys::from_pairs(&[(KeyName::Meshy, "test-meshy-key")])
}

fn accepted(outcome: Submitted) -> Value {
    let Submitted::Accepted { handle } = outcome.into_report().0 else {
        panic!("expected a task ID");
    };
    assert_eq!(handle, json!({"task_id": "task-1"}));
    handle
}

fn single_image() -> TestCall {
    let mut call = CallBuilder::new("mesh.generate", "latest@meshy");
    let image = call.file("image/png", b"front");
    call.request(json!({"image": image})).build()
}

fn image_body() -> Value {
    json!({
        "image_url": "data:image/png;base64,ZnJvbnQ=",
        "ai_model": "latest",
        "should_texture": true,
        "texture_model": "meshy-7",
        "enable_pbr": false,
        "target_formats": ["glb"],
    })
}

#[test]
fn a_single_image_is_submitted_polled_and_downloaded() {
    let call = single_image();
    let (adapter, transport) = adapter(
        &call,
        vec![
            post(
                "image-to-3d",
                image_body(),
                202,
                json!({"id": "task-1", "status": "PENDING"}),
            ),
            poll(json!({"id": "task-1", "status": "IN_PROGRESS"})),
            poll(
                json!({"id": "task-1", "status": "SUCCEEDED", "consumed_credits": 30,
                    "output": {"model_urls": {"glb": MODEL}}}),
            ),
            Expect::download(MODEL).reply(HttpResponse::new(200, GLB)),
        ],
        keys(),
    );
    let handle = accepted(block_on(adapter.submit(&call)));
    let Collected::Answered(answer) = block_on(adapter.collect(&call, &handle)) else {
        panic!("expected a model");
    };
    assert_eq!(answer.files["model"].bytes, GLB);
    assert_eq!(
        answer.data,
        json!({"facts": {"model_kind": "model/gltf-binary"}})
    );
    assert_eq!(answer.cost, None);
    transport.assert_done();
}

#[test]
fn multiview_puts_front_first_and_requests_fbx_to_keep_quads() {
    const FBX: &[u8] = b"Kaydara FBX Binary  \0";
    let mut call = CallBuilder::new("mesh.generate", "latest@meshy");
    let back = call.file("image/jpeg", b"back");
    let front = call.file("image/png", b"front");
    let call = call
        .request(json!({"views": {"back": back, "front": front},
        "quad": true, "texture": false, "face_limit": 4000}))
        .build();
    let (adapter, transport) = adapter(
        &call,
        vec![
            post(
                "multi-image-to-3d",
                json!({
                    "image_urls": ["data:image/png;base64,ZnJvbnQ=", "data:image/jpeg;base64,YmFjaw=="],
                    "ai_model": "latest", "should_texture": false, "enable_pbr": false,
                    "should_remesh": true, "target_polycount": 4000, "topology": "quad", "target_formats": ["fbx"]
                }),
                202,
                json!({"id": "task-1"}),
            ),
            poll(
                json!({"id": "task-1", "status": "SUCCEEDED", "output": {"model_urls": {"fbx": MODEL}}}),
            ),
            Expect::download(MODEL).reply(HttpResponse::new(200, FBX)),
        ],
        keys(),
    );
    let handle = accepted(block_on(adapter.submit(&call)));
    let Collected::Answered(answer) = block_on(adapter.collect(&call, &handle)) else {
        panic!("expected a model");
    };
    assert_eq!(answer.files["model"].kind, "model/fbx");
    transport.assert_done();
}

#[test]
fn a_glb_is_rigged_without_a_separate_paid_check() {
    let mut call = CallBuilder::new("mesh.rig", "rig@meshy");
    let model = call.file("model/gltf-binary", GLB);
    let call = call
        .request(json!({"model": model,
        "provider_options": {"meshy": {"height_meters": 1.8}}}))
        .build();
    let (adapter, transport) = adapter(
        &call,
        vec![
            post(
                "rigging",
                json!({"model_url": "data:model/gltf-binary;base64,Z2xURgIAAAA=",
            "animation_type": "biped", "skeleton_template": "mixamo", "height_meters": 1.8}),
                202,
                json!({"id": "task-1"}),
            ),
            poll(
                json!({"id": "task-1", "status": "SUCCEEDED", "output": {"rigged_character_glb_url": MODEL}}),
            ),
            Expect::download(MODEL).reply(HttpResponse::new(200, GLB)),
        ],
        keys(),
    );
    let handle = accepted(block_on(adapter.submit(&call)));
    let Collected::Answered(answer) = block_on(adapter.collect(&call, &handle)) else {
        panic!("expected a model");
    };
    assert_eq!(answer.files["model"].bytes, GLB);
    assert_eq!(
        answer.data,
        json!({"facts": {"riggable": null,
        "checked_rig_type": null, "advisory_override": false}})
    );
    transport.assert_done();
}

#[test]
fn a_quadruped_omits_the_schema_default_skeleton() {
    let mut call = CallBuilder::new("mesh.rig", "rig@meshy");
    let model = call.file("model/gltf-binary", GLB);
    let call = call
        .request(json!({"model": model, "rig_type": "quadruped", "skeleton": "mixamo"}))
        .build();
    let (adapter, transport) = adapter(
        &call,
        vec![post(
            "rigging",
            json!({"model_url": "data:model/gltf-binary;base64,Z2xURgIAAAA=",
                "animation_type": "quadruped"}),
            202,
            json!({"id": "task-1"}),
        )],
        keys(),
    );
    let _ = accepted(block_on(adapter.submit(&call)));
    transport.assert_done();
}

#[test]
fn invalid_rig_skeletons_are_refused_before_submit() {
    for (rig_type, skeleton) in [("biped", "not-a-skeleton"), ("quadruped", "meshyrig")] {
        let mut call = CallBuilder::new("mesh.rig", "rig@meshy");
        let model = call.file("model/gltf-binary", GLB);
        let call = call
            .request(json!({"model": model, "rig_type": rig_type, "skeleton": skeleton}))
            .build();
        let (adapter, transport) = adapter(&call, vec![], keys());
        assert!(matches!(
            block_on(adapter.submit(&call)).into_report().0,
            Submitted::Refused { .. }
        ));
        transport.assert_done();
    }
}

#[test]
fn a_refunded_failure_does_not_download_or_resubmit() {
    let call = single_image();
    let (adapter, transport) = adapter(
        &call,
        vec![
            post("image-to-3d", image_body(), 202, json!({"id": "task-1"})),
            poll(json!({"id": "task-1", "status": "FAILED", "consumed_credits": 0})),
        ],
        keys(),
    );
    let handle = accepted(block_on(adapter.submit(&call)));
    assert!(matches!(
        block_on(adapter.collect(&call, &handle)),
        Collected::Ended {
            cost: Some(Usd::ZERO),
            ..
        }
    ));
    transport.assert_done();
}

#[test]
fn an_ambiguous_submit_response_does_not_allow_an_automatic_repeat() {
    let call = single_image();
    let (adapter, transport) = adapter(
        &call,
        vec![post(
            "image-to-3d",
            image_body(),
            202,
            json!({"id": "../different"}),
        )],
        keys(),
    );
    assert!(matches!(
        block_on(adapter.submit(&call)),
        Submitted::Uncertain { .. }
    ));
    transport.assert_done();
}

#[test]
fn a_missing_key_refuses_locally() {
    let call = single_image();
    let (adapter, transport) = adapter(&call, vec![], Keys::from_pairs(&[]));
    assert_eq!(
        block_on(adapter.submit(&call)).into_report().0,
        Submitted::Refused {
            reason: "MESHY_API_KEY is not set".into()
        }
    );
    transport.assert_done();
}
