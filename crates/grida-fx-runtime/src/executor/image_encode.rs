//! Native PNG still to WebP (spec/image-encode.md). Only the runner publishes bytes.

use super::{
    Attempt, InstanceJob, STOPPED, adopt_file, deadline, failed, finish, ran_past, timeout_of,
};
use crate::engine::Cancel;
use crate::store::{Store, records::FileEntry};
use grida_fx_core::builtins::image_encode;
use grida_fx_core::val::Val;
use grida_fx_protocol::ErrorCode;
use image_webp::{ColorType, EncoderParams, WebPEncoder};
use indexmap::IndexMap;
use serde_json::json;
use std::io::{BufRead, BufReader, Seek};
use std::sync::Arc;
use tokio::sync::Semaphore;

// Bound concurrent full-frame allocations even for large fan-outs. A cancelled worker
// retains its permit until the codec returns, but can never publish a result.
static ENCODERS: Semaphore = Semaphore::const_new(2);

pub(super) async fn run(store: &Arc<Store>, job: &InstanceJob, cancel: &Cancel) -> Attempt {
    let invalid =
        |message: &str| Attempt::ran(failed(message)).with_code(Some(ErrorCode::InvalidParams));
    let Some(Val::File(input)) = job.with.get("image") else {
        return invalid("image.encode needs one PNG file");
    };
    let quality = match image_encode::validate(&job.with) {
        Ok(q) => q,
        Err(message) => return invalid(&message),
    };
    let source = match adopt_file(store, input) {
        Ok(source) => source,
        Err(error) => return error.attempt(),
    };
    let encode = async {
        let permit = ENCODERS
            .acquire()
            .await
            .expect("the encoder pool stays open");
        let store = Arc::clone(store);
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let path = store.file_path(&source.digest).map_err(|e| e.to_string())?;
            let mut file = std::fs::File::open(path).map_err(|_| "cannot open the source PNG")?;
            let (digest, size) =
                crate::store::hash_reader(&mut file).map_err(|_| "cannot read the source PNG")?;
            if digest != source.digest || size != source.size {
                return Err("image.encode source differs from its recorded digest".into());
            }
            file.rewind().map_err(|_| "cannot rewind the source PNG")?;
            webp(BufReader::new(file), quality)
        })
        .await
    };
    let bytes = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Attempt::ran(failed(STOPPED)),
        _ = deadline(timeout_of(job)) => return Attempt::ran(failed(&ran_past(job))),
        result = encode => match result {
            Ok(Ok(bytes)) => bytes,
            Ok(Err(message)) => return Attempt::ran(failed(&message)).with_code(Some(ErrorCode::NodeFailure)),
            Err(_) => return Attempt::ran(failed("the WebP encoder failed")).with_code(Some(ErrorCode::NodeError)),
        }
    };
    let file = store.put_bytes(&bytes).and_then(|stored| {
        store.file_value(&FileEntry {
            digest: stored.digest,
            size: stored.size,
            kind: "image/webp".into(),
            name: "image.webp".into(),
            key: None,
        })
    });
    let file = match file {
        Ok(file) => file,
        Err(error) => return Attempt::stopping(error.to_string(), IndexMap::new()),
    };
    let mut facts = IndexMap::from([
        ("source_digest".into(), json!(input.digest)),
        ("format".into(), json!("webp")),
        ("lossless".into(), json!(quality.is_none())),
    ]);
    if let Some(quality) = quality {
        facts.insert("quality".into(), json!(quality));
    }
    let outputs = IndexMap::from([("image".into(), Val::File(Box::new(file)))]);
    finish(store, job, outputs, facts, None)
}

fn webp(source: impl BufRead + Seek, quality: Option<u8>) -> Result<Vec<u8>, String> {
    let refused = |e: png::DecodingError| format!("image.encode needs a valid still PNG ({e})");
    let mut decoder = png::Decoder::new(source);
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().map_err(refused)?;
    let info = reader.info();
    if info.animation_control.is_some() || info.frame_control.is_some() {
        return Err("image.encode needs a still PNG, received an animated PNG".into());
    }
    if info.bit_depth == png::BitDepth::Sixteen {
        return Err("image.encode cannot preserve 16-bit PNG samples in WebP".into());
    }
    let (width, height) = (info.width, info.height);
    if width > 16_383 || height > 16_383 || width * height > 33_554_432 {
        return Err(
            "image.encode accepts at most 16383 pixels per side and 33554432 pixels total".into(),
        );
    }
    let size = reader
        .output_buffer_size()
        .ok_or("the source PNG is too large")?;
    let mut pixels = vec![0; size];
    let frame = reader.next_frame(&mut pixels).map_err(refused)?;
    reader.finish().map_err(refused)?;
    let color = match frame.color_type {
        png::ColorType::Rgb => ColorType::Rgb8,
        png::ColorType::Rgba => ColorType::Rgba8,
        png::ColorType::Grayscale => ColorType::L8,
        png::ColorType::GrayscaleAlpha => ColorType::La8,
        png::ColorType::Indexed => return Err("the source PNG palette did not expand".into()),
    };
    let mut bytes = Vec::new();
    let mut encoder = WebPEncoder::new(&mut bytes);
    if let Some(quality) = quality {
        let mut params = EncoderParams::default();
        params.use_lossy = true;
        params.lossy_quality = quality;
        encoder.set_params(params);
    }
    encoder
        .encode(&pixels[..frame.buffer_size()], width, height, color)
        .map_err(|e| format!("cannot encode WebP ({e})"))?;
    Ok(bytes)
}
