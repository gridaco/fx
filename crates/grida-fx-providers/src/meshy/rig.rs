//! Meshy rigging of a supplied GLB.

use super::{MeshyApi, check, data_uri};
use crate::BoxFuture;
use crate::adapter::{CallRequest, Collected, Identity, LongJob, Submitted};
use crate::wire::provider_options;
use serde_json::{Value, json};

const CAPABILITY: &str = "mesh.rig";
const IDENTITY: Identity = Identity {
    adapter: "meshy-rig",
    behavior: "1",
};
const GLB: &str = "model/gltf-binary";
const DEFAULT_SKELETON: &str = "mixamo";
const BIPED_SKELETONS: &[&str] = &[
    "meshyrig",
    DEFAULT_SKELETON,
    "ue5_mannequin",
    "max_biped",
    "unity_humanoid",
    "maya_human_ik",
    "blender_rigify_basic_human",
    "cc5_hd_neutral_base",
    "daz_genesis9",
];

pub(super) struct MeshyRig(pub(super) MeshyApi);

fn body(call: &CallRequest) -> Result<Value, String> {
    let mut params = provider_options(
        call,
        &[
            "input_task_id",
            "model_url",
            "animation_type",
            "skeleton_template",
        ],
    )?;
    let rig_type = call.request["rig_type"].as_str().unwrap_or("biped");
    let skeleton = call.request["skeleton"].as_str();
    match rig_type {
        "biped" => {
            let skeleton = skeleton.unwrap_or(DEFAULT_SKELETON);
            if !BIPED_SKELETONS.contains(&skeleton) {
                return Err("Unsupported Meshy skeleton".into());
            }
            params.insert("skeleton_template".into(), json!(skeleton));
        }
        "quadruped" if skeleton.is_none() || skeleton == Some(DEFAULT_SKELETON) => {}
        "quadruped" => return Err("Meshy takes a skeleton only for biped rigs".into()),
        _ => return Err("Meshy rig_type must be biped or quadruped".into()),
    }
    let model = data_uri(
        call,
        &call.request["model"],
        "the rig input",
        &[GLB],
        100_000_000,
    )?;
    params.insert("model_url".into(), json!(model));
    params.insert("animation_type".into(), json!(rig_type));
    Ok(Value::Object(params))
}

impl LongJob for MeshyRig {
    fn submit<'a>(&'a self, call: &'a CallRequest) -> BoxFuture<'a, Submitted> {
        Box::pin(async move {
            if let Err(reason) = check(call, CAPABILITY, &IDENTITY) {
                return self.0.refused(&reason);
            }
            self.0
                .submit(|| body(call).map(|body| ("/rigging", body)))
                .await
        })
    }

    fn collect<'a>(
        &'a self,
        _call: &'a CallRequest,
        handle: &'a Value,
    ) -> BoxFuture<'a, Collected> {
        Box::pin(self.0.collect(
            handle,
            "/output/rigged_character_glb_url",
            GLB,
            json!({"facts": {"riggable": null, "checked_rig_type": null, "advisory_override": false}}),
        ))
    }

    fn identity(&self) -> Option<Identity> {
        Some(IDENTITY)
    }
}
