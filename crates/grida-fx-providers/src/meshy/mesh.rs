//! Meshy's single-image and ordered multi-image generation.

use super::{MeshyApi, check, data_uri};
use crate::BoxFuture;
use crate::adapter::{CallRequest, Collected, Identity, LongJob, Submitted};
use crate::wire::provider_options;
use serde_json::{Value, json};

const CAPABILITY: &str = "mesh.generate";
const IDENTITY: Identity = Identity {
    adapter: "meshy-mesh",
    behavior: "1",
};
const VIEWS: [&str; 4] = ["front", "back", "left", "right"];
const IMAGE_KINDS: &[&str] = &["image/png", "image/jpeg", "image/webp"];

pub(super) struct MeshyMesh(pub(super) MeshyApi);

fn quad(call: &CallRequest) -> bool {
    call.request["quad"].as_bool().unwrap_or(false)
}

fn body(call: &CallRequest) -> Result<(&'static str, Value), String> {
    let mut params = provider_options(
        call,
        &[
            "ai_model",
            "image_url",
            "image_urls",
            "input_task_id",
            "should_texture",
            "enable_pbr",
            "should_remesh",
            "target_polycount",
            "topology",
            "target_formats",
        ],
    )?;
    let texture = call.request["texture"].as_bool().unwrap_or(true);
    let pbr = call.request["pbr"].as_bool().unwrap_or(false);
    if pbr && !texture {
        return Err("Meshy PBR requires texture".into());
    }
    let texture_model = params.remove("texture_model").unwrap_or(json!("meshy-7"));
    let (path, allowed_textures) = if !call.request["image"].is_null() {
        let image = data_uri(
            call,
            &call.request["image"],
            "the source image",
            IMAGE_KINDS,
            20_000_000,
        )?;
        params.insert("image_url".into(), json!(image));
        ("/image-to-3d", &["meshy-7", "meshy-n1", "meshy-6-lite"][..])
    } else {
        let views = call.request["views"]
            .as_object()
            .filter(|views| {
                views.len() >= 2
                    && views.contains_key("front")
                    && views.keys().all(|name| VIEWS.contains(&name.as_str()))
            })
            .ok_or("Meshy multiview needs front and at least one of back, left, right")?;
        let images = VIEWS
            .iter()
            .filter_map(|name| views.get(*name).map(|view| (name, view)))
            .map(|(name, view)| {
                data_uri(
                    call,
                    view,
                    &format!("the {name} view"),
                    IMAGE_KINDS,
                    20_000_000,
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        params.insert("image_urls".into(), json!(images));
        ("/multi-image-to-3d", &["meshy-7", "meshy-n1"][..])
    };
    if texture {
        if !texture_model
            .as_str()
            .is_some_and(|model| allowed_textures.contains(&model))
        {
            return Err(
                "Meshy does not take this texture_model for the selected image input".into(),
            );
        }
        if (pbr || quad(call)) && texture_model == "meshy-n1" {
            return Err("Meshy texture model meshy-n1 does not support PBR or quad meshes".into());
        }
        params.insert("texture_model".into(), texture_model);
    }
    let quad = quad(call);
    params.insert("ai_model".into(), json!(call.route.model));
    params.insert("should_texture".into(), json!(texture));
    params.insert("enable_pbr".into(), json!(pbr));
    params.insert(
        "target_formats".into(),
        if quad { json!(["fbx"]) } else { json!(["glb"]) },
    );
    if quad || !call.request["face_limit"].is_null() {
        params.insert("should_remesh".into(), json!(true));
        params.insert(
            "topology".into(),
            json!(if quad { "quad" } else { "triangle" }),
        );
    }
    if !call.request["face_limit"].is_null() {
        params.insert(
            "target_polycount".into(),
            call.request["face_limit"].clone(),
        );
    }
    Ok((path, Value::Object(params)))
}

impl LongJob for MeshyMesh {
    fn submit<'a>(&'a self, call: &'a CallRequest) -> BoxFuture<'a, Submitted> {
        Box::pin(async move {
            if let Err(reason) = check(call, CAPABILITY, &IDENTITY) {
                return self.0.refused(&reason);
            }
            self.0.submit(|| body(call)).await
        })
    }

    fn collect<'a>(&'a self, call: &'a CallRequest, handle: &'a Value) -> BoxFuture<'a, Collected> {
        let (pointer, kind) = if quad(call) {
            ("/output/model_urls/fbx", "model/fbx")
        } else {
            ("/output/model_urls/glb", "model/gltf-binary")
        };
        Box::pin(self.0.collect(
            handle,
            pointer,
            kind,
            json!({"facts": {"model_kind": kind}}),
        ))
    }

    fn identity(&self) -> Option<Identity> {
        Some(IDENTITY)
    }
}
