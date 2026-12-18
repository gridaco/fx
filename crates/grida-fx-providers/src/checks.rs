//! The checks more than one route makes: the engine's before a send (spec/adapters.md §4), and the
//! answer checks (spec/adapters.md §3.4; spec/capabilities.md).
//!
//! **Before a send.** The engine refuses a call of an adapter FX ships, or of a project adapter
//! (spec/adapters.md §9), before the adapter sees it ([`before_send`]): its route's contract
//! against the adapter's [`Identity`] ([`contract`]), then the adapter's own judgement of its other
//! contract members, then the request against its capability and route ([`request_on_route`]). The adapters' own
//! guards for direct callers call [`serves`] and [`contract`] too, so the engine and an adapter
//! never disagree on a contract.
//!
//! **Answers.** Adapters' `check`s call these, so two routes never disagree on what "an exact
//! size", "an MP3" or "meets the schema" means, and each keeps its own sentences where they differ
//! (a missing file, an unreadable size). [`every_route`] is the check spec/capabilities.md gives a
//! capability for every route (its *Every route's check*, or *Check*; never *A route's check*):
//! what the engine holds an answer of an adapter FX ships, or of a project adapter, to after the
//! adapter's own check ([`every_route_with`], with the adapter's redactor), and what an answer no
//! adapter of FX made is held to, a stand-in's on a route FX has no adapter for or one a project
//! adapter serves (spec/protocol.md §6.1, *Stand-in answers*; [`crate::stand_in`]).
//!
//! A check judges the call (its route, request, files and take) and the answer alone, never
//! anything its adapter's send or collect kept (spec/adapters.md §3.4), so a stand-in's answer can
//! be held to it.
//!
//! [`ClipFacts`] are the facts a clip's answer carries as `data` (spec/capabilities.md §6), which
//! fal's video adapter takes from the clip it downloads and the stand-in checks from the clip a
//! stand-in answers.

use crate::adapter::{Answer, AnsweredFile, CallRequest, Identity, RouteRef};
use crate::capabilities;
use crate::redact::{Redactor, bounded};
use crate::wire;
use grida_fx_core::image_format::ImageFormat;
use grida_fx_core::text::decode_text;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io::Cursor;

/// The longest schema refusal ([`structured`]), in characters.
pub const SCHEMA_REFUSAL_CHARS: usize = 500;

/// The longest kind a refusal shows.
pub const MAX_KIND_CHARS: usize = 96;

/// The kind of every audio answer FX ships (spec/capabilities.md §9–§11).
const MP3: &str = "audio/mpeg";

// ---------------------------------------------------------------------------------------------
// Before a send

/// `<route> is not a <capability> route this adapter serves` (spec/adapters.md §4 step 1).
pub fn not_served(route: &RouteRef) -> String {
    format!(
        "{} is not a {} route this adapter serves",
        route.id(),
        route.capability
    )
}

/// Whether `contract` is one an adapter named `adapter` serves (spec/adapters.md §4 step 1):
/// `null`, or an object whose `adapter`, when present, is `adapter`, and whose `adapter_behavior`,
/// when present, is one `behaves` accepts. A `null` member counts as absent; any other contract
/// is refused.
pub fn serves(contract: &Value, adapter: &str, behaves: impl Fn(&Value) -> bool) -> bool {
    let contract = match contract {
        Value::Null => return true,
        Value::Object(contract) => contract,
        _ => return false,
    };
    let named = match contract.get("adapter") {
        None | Some(Value::Null) => true,
        Some(name) => name.as_str() == Some(adapter),
    };
    let behaved = match contract.get("adapter_behavior") {
        None | Some(Value::Null) => true,
        Some(value) => behaves(value),
    };
    named && behaved
}

/// Step 1 of spec/adapters.md §4 for an adapter of `identity`: the route's contract is one it
/// [`serves`], its behaviour compared as canonical JSON ([`Identity::behaves`]). Refused with
/// [`not_served`].
pub fn contract(route: &RouteRef, identity: &Identity) -> Result<(), String> {
    let behaves = |value: &Value| identity.behaves(value);
    if serves(&route.contract, identity.adapter, behaves) {
        Ok(())
    } else {
        Err(not_served(route))
    }
}

/// Step 2 of spec/adapters.md §4: the request against its capability
/// ([`capabilities::check_request`]) for a capability FX ships; `Ok` for any other, which
/// spec/capabilities.md does not define.
pub fn request(capability: &str, request: &Value) -> Result<(), String> {
    match capabilities::capability(capability) {
        Some(_) => capabilities::check_request(capability, request),
        None => Ok(()),
    }
}

/// Checks the request and enforces the route's output format before any paid work.
pub fn request_on_route(call: &CallRequest) -> Result<(), String> {
    request(&call.route.capability, &call.request)?;
    match call.route.capability.as_str() {
        "image.generate" => {
            let format = capabilities::image_output_format(&call.request)?;
            if !format.is_supported(&call.route.limits.image_output_features) {
                return Err(format!(
                    "{} does not support output_format {}",
                    call.route.id(),
                    format.as_str()
                ));
            }
            if !wire::is_absent(call.request.get("output_format")) {
                let provider = &call.route.provider;
                let options = wire::provider_options(call, &[])?;
                if call.request["provider_options"][provider]
                    .get("output_format")
                    .is_some()
                {
                    return Err(format!(
                        "provider_options.{provider}.output_format is a member FX owns"
                    ));
                }
                // A published wire schema can require a route default (GG discovery sets PNG).
                // It may coexist with the normalized request when both select the same format.
                if options
                    .get("output_format")
                    .is_some_and(|value| value.as_str() != Some(format.as_str()))
                {
                    return Err(format!(
                        "contract.provider_options.{provider}.output_format is a member FX owns"
                    ));
                }
            }
        }
        "image.decompose" => {
            let source = wire::request_file(call, &call.request["image"], "image")?;
            if !matches!(
                source.kind.as_str(),
                "image/png" | "image/jpeg" | "image/webp" | "image/gif"
            ) {
                return Err("image.decompose needs a PNG, JPEG, WebP or GIF image".into());
            }
        }
        _ => {}
    }
    Ok(())
}

/// The request guard for existing image adapters whose wire and answer use PNG.
pub(crate) fn png_image_request(call: &CallRequest) -> Result<(), String> {
    request_on_route(call)?;
    if call.route.capability == "image.generate"
        && capabilities::image_output_format(&call.request)? != ImageFormat::Png
    {
        return Err("this image adapter serves only PNG output".into());
    }
    Ok(())
}

/// The engine's refusals before a send or submit of an adapter of `identity`, in order
/// (spec/adapters.md §4 steps 1 and 2): [`contract`]; `own`, the adapter's judgement of its other
/// contract members; [`request_on_route`]. The first refusal is the sentence, not yet redacted.
pub fn before_send(
    call: &CallRequest,
    identity: &Identity,
    own: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    contract(&call.route, identity)?;
    own()?;
    request_on_route(call)
}

// ---------------------------------------------------------------------------------------------
// Answers

/// [`every_route_with`] with the default redactor, which masks the known secret shapes only.
pub fn every_route(call: &CallRequest, answer: &Answer) -> Result<(), String> {
    every_route_with(call, answer, &Redactor::default())
}

/// The check spec/capabilities.md gives the call's capability for every route, by its section:
/// - `image.generate`, `image.edit` (§2, §3): validate the requested output format, or run the
///   PNG image, exact size and background checks;
/// - `image.decompose` (§15): validate the layer names and aligned PNG canvases;
/// - `structured.generate` (§4): [`structured`];
/// - `music.generate` (§9): [`audio_signature`];
/// - `sound.generate`, `speech.generate` (§10, §11): [`audio`], labelled with the capability;
/// - `background.remove` (§12): [`wire::check_png`];
/// - `text.generate` (§16): the completed UTF-8 text file.
///
/// A named file that is missing is refused as `the answer holds no <name>`. Any other capability
/// has no such check: `Ok`. `redactor` is the one [`structured`] and [`audio`] redact what they
/// quote with: the adapter's, when the engine checks an adapter's answer.
pub fn every_route_with(
    call: &CallRequest,
    answer: &Answer,
    redactor: &Redactor,
) -> Result<(), String> {
    let capability = call.route.capability.as_str();
    match capability {
        "image.generate" => generation(call, answer),
        "image.edit" => png_image(call, answer),
        "image.decompose" => decomposition(answer),
        "structured.generate" => structured(call, answer, redactor),
        "music.generate" => audio_signature(named(answer, "audio")?),
        "sound.generate" | "speech.generate" => {
            audio(answer.files.get("audio"), capability, redactor)
        }
        "background.remove" => {
            let image = named(answer, "image")?;
            wire::check_png(&image.kind, &image.bytes)
        }
        "text.generate" => generated_text(answer, redactor),
        _ => Ok(()),
    }
}

fn generated_text(answer: &Answer, redactor: &Redactor) -> Result<(), String> {
    let text = named(answer, "text")?;
    if let Some(name) = answer.files.keys().find(|name| *name != "text") {
        let name = bounded(&redactor.redact(name), MAX_KIND_CHARS);
        return Err(format!("text.generate returns no file named {name}"));
    }
    if text.kind != "text/plain" {
        return Err("text.generate returns text as text/plain".into());
    }
    if !answer.data.is_null() {
        return Err("text.generate returns no data".into());
    }
    let decoded =
        decode_text(&text.bytes, "the answer's text").map_err(|error| error.to_string())?;
    if decoded.trim().is_empty() {
        return Err("the answer holds no nonblank text".into());
    }
    Ok(())
}

fn png_image(call: &CallRequest, answer: &Answer) -> Result<(), String> {
    let size = wire::parse_size(call.request.get("size"))?;
    image(call, named(answer, "image")?, size)
}

fn generation(call: &CallRequest, answer: &Answer) -> Result<(), String> {
    let format = capabilities::image_output_format(&call.request)?;
    if format == ImageFormat::Png {
        return png_image(call, answer);
    }
    let generated = named(answer, "image")?;
    for name in answer.files.keys() {
        if name != "image" && !(name == "preview" && format == ImageFormat::Svg) {
            return Err("image.generate returned an unexpected file".into());
        }
    }
    if !answer.data.is_null() {
        return Err("image.generate returns no data".into());
    }
    if generated.kind != format.mime() {
        return Err(format!("the answer must be {}", format.mime()));
    }
    match format {
        ImageFormat::Svg => {
            svg(&generated.bytes)?;
            if let Some(preview) = answer.files.get("preview") {
                png_dimensions(preview).map_err(|_| "preview is not a decodable PNG")?;
            }
            Ok(())
        }
        ImageFormat::Gif => gif(&generated.bytes),
        ImageFormat::Png => unreachable!(),
    }
}

/// A valid flattened PNG from an SVG request whose primary artifact is missing.
pub fn svg_preview_only(call: &CallRequest, answer: &Answer) -> bool {
    call.route.capability == "image.generate"
        && capabilities::image_output_format(&call.request) == Ok(ImageFormat::Svg)
        && answer.data.is_null()
        && answer.files.len() == 1
        && answer
            .files
            .get("preview")
            .is_some_and(|preview| png_dimensions(preview).is_ok())
}

/// Validate the SVG document without rendering it or resolving external resources.
fn svg(bytes: &[u8]) -> Result<(), String> {
    let invalid = || "the image data is not an SVG document".to_string();
    let text = std::str::from_utf8(bytes).map_err(|_| invalid())?;
    let options = roxmltree::ParsingOptions {
        allow_dtd: false,
        nodes_limit: 1_000_000,
    };
    let document = roxmltree::Document::parse_with_options(text, options).map_err(|_| invalid())?;
    if document
        .root_element()
        .has_tag_name(("http://www.w3.org/2000/svg", "svg"))
    {
        Ok(())
    } else {
        Err(invalid())
    }
}

/// Decode the complete GIF. Storage uses the original bytes, including delays and loop count.
fn gif(bytes: &[u8]) -> Result<(), String> {
    let invalid = || "the image data is not a decodable GIF".to_string();
    let mut options = gif::DecodeOptions::new();
    options.check_frame_consistency(true);
    options.check_lzw_end_code(true);
    let mut decoder = options.read_info(bytes).map_err(|_| invalid())?;
    if decoder.read_next_frame().map_err(|_| invalid())?.is_none() {
        return Err(invalid());
    }
    while decoder.read_next_frame().map_err(|_| invalid())?.is_some() {}
    Ok(())
}

/// Decode a PNG row at a time and return its canvas size.
fn png_dimensions(file: &AnsweredFile) -> Result<(u32, u32), String> {
    wire::check_png(&file.kind, &file.bytes)?;
    let invalid = || "the image data is not decodable".to_string();
    let mut reader = png::Decoder::new(Cursor::new(&file.bytes))
        .read_info()
        .map_err(|_| invalid())?;
    let size = (reader.info().width, reader.info().height);
    while reader.next_row().map_err(|_| invalid())?.is_some() {}
    reader.finish().map_err(|_| invalid())?;
    Ok(size)
}

/// The answer's explicit layer order. Every file must appear exactly once.
pub fn layer_names(answer: &Answer) -> Result<Vec<&str>, String> {
    let invalid = || {
        "image.decompose needs data.layers listing at least two distinct answer files".to_string()
    };
    let names = answer
        .data
        .as_object()
        .filter(|data| data.len() == 1)
        .and_then(|data| data.get("layers"))
        .and_then(Value::as_array)
        .filter(|names| names.len() >= 2 && names.len() == answer.files.len())
        .ok_or_else(invalid)?;
    let mut seen = BTreeSet::new();
    names
        .iter()
        .map(|value| {
            value
                .as_str()
                .filter(|name| {
                    !name.is_empty() && answer.files.contains_key(*name) && seen.insert(*name)
                })
                .ok_or_else(invalid)
        })
        .collect()
}

fn decomposition(answer: &Answer) -> Result<(), String> {
    let names = layer_names(answer)?;
    let mut canvas = None;
    for (index, name) in names.into_iter().enumerate() {
        let size = png_dimensions(&answer.files[name])
            .map_err(|_| format!("layer {} is not a decodable PNG", index + 1))?;
        if canvas.is_some_and(|canvas| canvas != size) {
            return Err("image.decompose layers must share canvas dimensions".into());
        }
        canvas = Some(size);
    }
    Ok(())
}

/// The answer's file `name`: `the answer holds no <name>` when it has none.
fn named<'a>(answer: &'a Answer, name: &str) -> Result<&'a AnsweredFile, String> {
    answer
        .files
        .get(name)
        .ok_or_else(|| format!("the answer holds no {name}"))
}

/// The image checks of spec/capabilities.md §2 on an answer's picture ([`wire::check_image`]):
/// `size` is the exact size the route read from the request (`None` for none), and the
/// background is the request's (`auto` when absent).
pub fn image(
    call: &CallRequest,
    image: &AnsweredFile,
    size: Option<(u32, u32)>,
) -> Result<(), String> {
    let background = call
        .request
        .get("background")
        .and_then(Value::as_str)
        .unwrap_or("auto");
    wire::check_image(&image.kind, &image.bytes, size, background)
}

/// An audio file's bytes carry its kind's signature ([`wire::matches_signature`]): `audio bytes
/// do not match declared media type <kind>`.
pub fn audio_signature(audio: &AnsweredFile) -> Result<(), String> {
    if wire::matches_signature(&audio.kind, &audio.bytes) {
        Ok(())
    } else {
        Err(format!(
            "audio bytes do not match declared media type {}",
            audio.kind
        ))
    }
}

/// The audio check of spec/capabilities.md §10–§11, in order: not empty (`<label> returned no
/// audio data`, also when there is no file); an MP3 (`requested mp3 but received <kind>`, the
/// kind redacted and cut to [`MAX_KIND_CHARS`], since a provider's header may echo anything);
/// the MP3 signature (`audio bytes do not match declared media type audio/mpeg`).
pub fn audio(audio: Option<&AnsweredFile>, label: &str, redactor: &Redactor) -> Result<(), String> {
    let Some(audio) = audio.filter(|file| !file.bytes.is_empty()) else {
        return Err(format!("{label} returned no audio data"));
    };
    if audio.kind != MP3 {
        let kind = bounded(&redactor.redact(&audio.kind), MAX_KIND_CHARS);
        return Err(format!("requested mp3 but received {kind}"));
    }
    if !wire::matches_signature(MP3, &audio.bytes) {
        return Err(format!(
            "audio bytes do not match declared media type {MP3}"
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Structured output

/// The check of spec/capabilities.md §4: `data.json` (`the answer holds no json value` when
/// there is none) meets the request's **original** schema ([`request_schema`]), as given and not
/// as a route reshapes it, under draft 2020-12 with `format` not asserted. The refusal is
/// `<where>: <message>` for the error at the smallest instance location (segment by segment,
/// indexes by number before names by text, a location before the longer ones it starts), where is
/// the location's segments joined with `/`, or `the answer` at the root. It is redacted with
/// `redactor` and cut to [`SCHEMA_REFUSAL_CHARS`].
pub fn structured(call: &CallRequest, answer: &Answer, redactor: &Redactor) -> Result<(), String> {
    let Some(value) = answer.data.get("json") else {
        return Err("the answer holds no json value".into());
    };
    let schema = request_schema(call)?;
    let validator = schema_validator(&schema)?;
    let mut errors: Vec<(Vec<Segment>, String)> = validator
        .iter_errors(value)
        .map(|error| {
            let path = error
                .instance_path()
                .segments()
                .map(|segment| match segment {
                    jsonschema::paths::LocationSegment::Index(i) => Segment::Index(i),
                    jsonschema::paths::LocationSegment::Property(name) => {
                        Segment::Name(name.into_owned())
                    }
                })
                .collect();
            (path, error.to_string())
        })
        .collect();
    errors.sort_by(|a, b| a.0.cmp(&b.0));
    let Some((path, message)) = errors.first() else {
        return Ok(());
    };
    let place = if path.is_empty() {
        "the answer".to_string()
    } else {
        path.iter()
            .map(Segment::to_string)
            .collect::<Vec<_>>()
            .join("/")
    };
    let refusal = redactor.redact(&format!("{place}: {message}"));
    Err(refusal.chars().take(SCHEMA_REFUSAL_CHARS).collect())
}

/// The validator of a request's original schema: draft 2020-12, `format` not asserted, no remote
/// references (nothing is fetched). `a structured call's schema is not a JSON Schema (draft
/// 2020-12)` when it does not compile.
pub fn schema_validator(schema: &Value) -> Result<jsonschema::Validator, String> {
    jsonschema::draft202012::options()
        .should_validate_formats(false)
        .build(schema)
        .map_err(|_| "a structured call's schema is not a JSON Schema (draft 2020-12)".to_string())
}

/// The schema a request file holds: `schema has no bytes to send` (no such file, or no bytes), `a
/// structured call's schema is not a JSON file`, `a structured call's schema is a JSON object`.
pub fn schema_file(call: &CallRequest, value: &Value) -> Result<Value, String> {
    let file = wire::request_file(call, value, "schema")?;
    let bytes = wire::read_file(file, "schema")?;
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(schema @ Value::Object(_)) => Ok(schema),
        Ok(_) => Err("a structured call's schema is a JSON object".into()),
        Err(_) => Err("a structured call's schema is not a JSON file".into()),
    }
}

/// The request's original schema (`file | object`): inline, or read from its file
/// ([`schema_file`]); `structured.generate needs schema` when it is neither.
pub fn request_schema(call: &CallRequest) -> Result<Value, String> {
    match call.request.get("schema") {
        Some(value) if capabilities::is_file_value(value) => schema_file(call, value),
        Some(schema @ Value::Object(_)) => Ok(schema.clone()),
        _ => Err("structured.generate needs schema".into()),
    }
}

/// One validation error's instance location, ordered as spec/protocol.md §6.2 orders them:
/// segment by segment, indexes by number before names by text, a location before the longer
/// locations it starts.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Segment {
    Index(usize),
    Name(String),
}

impl std::fmt::Display for Segment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Segment::Index(i) => write!(f, "{i}"),
            Segment::Name(name) => f.write_str(name),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Clips

/// A clip's file facts, as the answer's `data.facts` carries them (spec/capabilities.md §6).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClipFacts {
    pub width: u32,
    pub height: u32,
    /// Seconds, rounded to 6 places.
    pub duration_seconds: f64,
    /// Frames per second, rounded to 6 places.
    pub fps: f64,
}

impl ClipFacts {
    /// The facts of an MP4's first video track, when it has one with a positive frame rate and a
    /// duration. Otherwise the sentence: `the file carries no video stream`, or the reader's own.
    pub fn of_mp4(bytes: &[u8]) -> Result<ClipFacts, String> {
        let no_stream = || "the file carries no video stream".to_string();
        match grida_fx_core::facts::video_facts(bytes, "video/mp4") {
            Ok(Some(facts)) => match (facts.duration, facts.fps) {
                (Some(duration), Some(fps))
                    if duration.is_finite() && fps.is_finite() && fps > 0.0 =>
                {
                    Ok(ClipFacts {
                        width: facts.width,
                        height: facts.height,
                        duration_seconds: duration,
                        fps,
                    })
                }
                _ => Err(no_stream()),
            },
            Ok(None) => Err(no_stream()),
            Err(reason) => Err(format!("the clip cannot be read: {reason}")),
        }
    }

    /// `{"width", "height", "duration_seconds", "fps"}`.
    pub fn to_json(self) -> Value {
        let number = |x: f64| grida_fx_core::value::number(x).unwrap_or(Value::Null);
        json!({
            "width": self.width,
            "height": self.height,
            "duration_seconds": number(self.duration_seconds),
            "fps": number(self.fps),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::Secret;
    use crate::testing::{CallBuilder, media};

    fn answer(name: &str, kind: &str, bytes: &[u8]) -> Answer {
        Answer::new(Value::Null, None).with_file(name, kind, bytes.to_vec())
    }

    #[test]
    fn every_route_requires_one_nonblank_utf8_text_file() {
        let call = CallBuilder::new("text.generate", "text-a@acme").build();
        let valid = answer("text", "text/plain", "  café\r\n".as_bytes());
        assert_eq!(every_route(&call, &valid), Ok(()));
        let cases = [
            (
                answer("report", "text/plain", b"hi"),
                "the answer holds no text",
            ),
            (
                valid
                    .clone()
                    .with_file("extra", "text/plain", b"hi".to_vec()),
                "text.generate returns no file named extra",
            ),
            (
                answer("text", "text/markdown", b"hi"),
                "text.generate returns text as text/plain",
            ),
            (
                Answer::new(json!({"text": "hi"}), None).with_file(
                    "text",
                    "text/plain",
                    b"hi".to_vec(),
                ),
                "text.generate returns no data",
            ),
            (
                answer("text", "text/plain", b"\xff"),
                "the answer's text is not UTF-8 text",
            ),
            (
                answer("text", "text/plain", b"\xef\xbb\xbf \n"),
                "the answer holds no nonblank text",
            ),
        ];
        for (file, refusal) in cases {
            assert_eq!(every_route(&call, &file), Err(refusal.to_string()));
        }
    }

    #[test]
    fn every_route_checks_pictures_by_the_requests_size_and_background() {
        let call = CallBuilder::new("image.generate", "img-a@acme")
            .request(json!({"prompt": "p", "size": "4x4", "background": "opaque"}))
            .build();
        let opaque = media::png(4, 4, Some(255));
        assert_eq!(
            every_route(&call, &answer("image", "image/png", &opaque)),
            Ok(())
        );
        assert_eq!(
            every_route(
                &call,
                &answer("image", "image/png", &media::png(2, 4, None))
            ),
            Err("the image is 2x4, not 4x4".into())
        );
        assert_eq!(
            every_route(
                &call,
                &answer("image", "image/png", &media::png_one_pixel_alpha(4, 4, 0))
            ),
            Err("the picture asked for as opaque has transparent pixels".into())
        );
        assert_eq!(
            every_route(&call, &Answer::new(Value::Null, None)),
            Err("the answer holds no image".into())
        );
        let shapeless = CallBuilder::new("image.edit", "img-a@acme")
            .request(json!({"prompt": "p", "size": "big"}))
            .build();
        assert_eq!(
            every_route(&shapeless, &answer("image", "image/png", &opaque)),
            Err("size must be auto or WIDTHxHEIGHT".into())
        );
        let transparent = CallBuilder::new("image.edit", "img-a@acme")
            .request(json!({"prompt": "p", "size": "auto", "background": "transparent"}))
            .build();
        // An alpha channel with every pixel opaque (a painted checkerboard) is not transparent.
        assert_eq!(
            every_route(&transparent, &answer("image", "image/png", &opaque)),
            Err("the picture asked for as transparent has no transparent pixels".into())
        );
        assert_eq!(
            every_route(
                &transparent,
                &answer("image", "image/png", &media::png(4, 4, Some(0)))
            ),
            Ok(())
        );
        assert_eq!(
            every_route(
                &transparent,
                &answer("image", "image/png", &media::png(4, 4, None))
            ),
            Err("the picture asked for as transparent has no alpha channel".into())
        );
    }

    #[test]
    fn the_send_checks_distinguish_route_formats_from_legacy_png_adapters() {
        let call = |format, features| {
            CallBuilder::new("image.generate", "img-a@acme")
                .request(json!({"prompt": "p", "output_format": format}))
                .limits(crate::adapter::RouteLimits {
                    image_output_features: features,
                    ..Default::default()
                })
                .build()
        };
        assert!(png_image_request(&call("png", BTreeSet::new())).is_ok());
        assert!(request_on_route(&call("svg", BTreeSet::new())).is_err());
        let svg = BTreeSet::from(["svg_output".to_string()]);
        assert!(request_on_route(&call("png", svg.clone())).is_err());
        let svg_call = call("svg", svg);
        assert!(request_on_route(&svg_call).is_ok());
        assert!(png_image_request(&svg_call).is_err());

        let mut decompose = CallBuilder::new("image.decompose", "img-a@acme");
        let image = decompose.file("image/svg+xml", b"<svg/>");
        let decompose = decompose.request(json!({"image": image})).build();
        assert_eq!(
            request_on_route(&decompose),
            Err("image.decompose needs a PNG, JPEG, WebP or GIF image".into())
        );
    }

    #[test]
    fn an_explicit_output_format_cannot_be_overridden_with_provider_options() {
        let legacy = json!({
            "prompt": "p",
            "provider_options": {"acme": {"output_format": "jpeg"}},
        });
        let on = |request, contract| {
            CallBuilder::new("image.generate", "img-a@acme")
                .request(request)
                .contract(contract)
                .build()
        };
        assert!(request_on_route(&on(legacy.clone(), json!({}))).is_ok());
        let mut explicit = legacy;
        explicit["output_format"] = json!("png");
        assert_eq!(
            request_on_route(&on(explicit, json!({}))),
            Err("provider_options.acme.output_format is a member FX owns".into())
        );
        assert_eq!(
            request_on_route(&on(
                json!({"prompt": "p", "output_format": "png"}),
                json!({"provider_options": {"acme": {"output_format": "jpeg"}}}),
            )),
            Err("contract.provider_options.acme.output_format is a member FX owns".into())
        );
        assert!(
            request_on_route(&on(
                json!({"prompt": "p", "output_format": "png"}),
                json!({"provider_options": {"acme": {"output_format": "png"}}}),
            ))
            .is_ok()
        );
    }

    #[test]
    fn svg_validation_checks_xml_and_recognizes_only_a_valid_preview_on_failure() {
        let call = CallBuilder::new("image.generate", "img-a@acme")
            .request(json!({"prompt": "p", "output_format": "svg"}))
            .build();
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg"><g/></svg>"#;
        let preview = media::png(2, 2, None);
        let primary = answer("image", "image/svg+xml", svg);
        assert!(every_route(&call, &primary).is_ok());
        let both = primary.with_file("preview", "image/png", preview.clone());
        assert!(every_route(&call, &both).is_ok());
        assert!(!svg_preview_only(&call, &both));

        let preview = answer("preview", "image/png", &preview);
        assert!(svg_preview_only(&call, &preview));
        assert_eq!(
            every_route(&call, &preview),
            Err("the answer holds no image".into())
        );
        assert!(!svg_preview_only(
            &call,
            &answer("preview", "image/png", b"partial")
        ));
        let invalid: &[&[u8]] = &[
            br#"<html xmlns="http://www.w3.org/2000/svg"/>"#,
            br#"<svg xmlns="http://www.w3.org/2000/svg"><g></svg>"#,
            br#"<!DOCTYPE svg [<!ENTITY example SYSTEM "file:///outside">]><svg xmlns="http://www.w3.org/2000/svg">&example;</svg>"#,
        ];
        for document in invalid {
            assert!(every_route(&call, &answer("image", "image/svg+xml", document)).is_err());
        }
    }

    #[test]
    fn gif_validation_checks_past_the_first_frame() {
        let call = CallBuilder::new("image.generate", "img-a@acme")
            .request(json!({"prompt": "p", "output_format": "gif"}))
            .build();
        let mut bytes = Vec::new();
        {
            let mut encoder = gif::Encoder::new(&mut bytes, 1, 1, &[0, 0, 0, 255, 20, 20]).unwrap();
            for (delay, pixel) in [(5, 0), (17, 1)] {
                let mut frame = gif::Frame::from_indexed_pixels(1, 1, vec![pixel], None);
                frame.delay = delay;
                encoder.write_frame(&frame).unwrap();
            }
        }
        let complete = answer("image", "image/gif", &bytes);
        assert!(every_route(&call, &complete).is_ok());
        assert_eq!(complete.files["image"].bytes, bytes);
        bytes.truncate(bytes.len() - 3);
        assert!(every_route(&call, &answer("image", "image/gif", &bytes)).is_err());
    }

    #[test]
    fn decomposition_has_exactly_the_named_layers_in_one_canvas() {
        let call = CallBuilder::new("image.decompose", "img-a@acme").build();
        let layers = Answer::new(json!({"layers": ["rear", "front"]}), None)
            .with_file("front", "image/png", media::png(4, 3, Some(0)))
            .with_file("rear", "image/png", media::png(4, 3, None));
        assert_eq!(layer_names(&layers).unwrap(), ["rear", "front"]);
        assert!(every_route(&call, &layers).is_ok());
        let mut wrong_layers = layers.clone();
        wrong_layers.data = json!({"layers": ["rear", "rear"]});
        assert!(every_route(&call, &wrong_layers).is_err());
        wrong_layers.data = json!({"layers": ["rear"]});
        assert!(every_route(&call, &wrong_layers).is_err());
        let misaligned = layers.with_file("front", "image/png", media::png(4, 2, Some(0)));
        assert_eq!(
            every_route(&call, &misaligned),
            Err("image.decompose layers must share canvas dimensions".into())
        );
    }

    #[test]
    fn every_route_checks_audio_and_cutouts() {
        let music = CallBuilder::new("music.generate", "song-a@acme").build();
        assert_eq!(
            every_route(&music, &answer("audio", "audio/mpeg", media::MP3)),
            Ok(())
        );
        assert_eq!(
            every_route(&music, &answer("audio", "audio/mpeg", b"not audio")),
            Err("audio bytes do not match declared media type audio/mpeg".into())
        );
        for capability in ["sound.generate", "speech.generate"] {
            let call = CallBuilder::new(capability, "sfx-a@acme").build();
            assert_eq!(
                every_route(&call, &answer("audio", "audio/mpeg", media::MP3_FRAME)),
                Ok(())
            );
            assert_eq!(
                every_route(&call, &answer("audio", "audio/mpeg", b"")),
                Err(format!("{capability} returned no audio data"))
            );
            assert_eq!(
                every_route(&call, &answer("audio", "audio/wav", media::WAV)),
                Err("requested mp3 but received audio/wav".into())
            );
            assert_eq!(
                every_route(&call, &answer("audio", "audio/mpeg", media::WAV)),
                Err("audio bytes do not match declared media type audio/mpeg".into())
            );
        }
        let cutout = CallBuilder::new("background.remove", "cut-a@acme").build();
        assert_eq!(
            every_route(
                &cutout,
                &answer("image", "image/png", &media::png(2, 2, Some(0)))
            ),
            Ok(())
        );
        assert_eq!(
            every_route(&cutout, &answer("image", "image/png", media::JPEG_HEAD)),
            Err("the answer is image/jpeg, not image/png".into())
        );
        assert_eq!(
            every_route(&cutout, &answer("image", "image/webp", b"RIFF")),
            Err("the answer is image/webp, not image/png".into())
        );
    }

    #[test]
    fn every_route_checks_structured_answers_against_the_original_schema() {
        let schema = json!({"type": "object", "properties": {"n": {"type": "integer"},
            "tags": {"type": "array", "items": {"type": "string"}}}, "required": ["n"],
            "format_note": "kept"});
        let inline = CallBuilder::new("structured.generate", "text-a@acme")
            .request(json!({"prompt": "p", "schema": schema}))
            .build();
        let json_answer = |value: Value| Answer::new(json!({"json": value}), None);
        assert_eq!(every_route(&inline, &json_answer(json!({"n": 1}))), Ok(()));
        assert_eq!(
            every_route(&inline, &json_answer(json!({"n": "1", "tags": [1]}))),
            Err(r#"n: "1" is not of type "integer""#.into()),
            "the smallest location wins"
        );
        assert_eq!(
            every_route(&inline, &json_answer(json!({"tags": ["a", 2]}))),
            Err(r#"the answer: "n" is a required property"#.into())
        );
        assert_eq!(
            every_route(&inline, &Answer::new(json!({}), None)),
            Err("the answer holds no json value".into())
        );
        let mut builder = CallBuilder::new("structured.generate", "text-a@acme");
        let file = builder.file("json", schema.to_string().as_bytes());
        let from_file = builder
            .request(json!({"prompt": "p", "schema": file}))
            .build();
        assert_eq!(
            every_route(&from_file, &json_answer(json!({"n": 2, "tags": ["x"]}))),
            Ok(())
        );
        assert_eq!(
            every_route(&from_file, &json_answer(json!({"n": 2, "tags": ["x", 3]}))),
            Err(r#"tags/1: 3 is not of type "string""#.into())
        );
        let unknown = CallBuilder::new("structured.generate", "text-a@acme")
            .request(json!({"prompt": "p", "schema": {"file": "f".repeat(64)}}))
            .build();
        assert_eq!(
            every_route(&unknown, &json_answer(json!({}))),
            Err("schema has no bytes to send".into())
        );
    }

    #[test]
    fn a_schema_refusal_is_redacted_and_cut() {
        let call = CallBuilder::new("structured.generate", "text-a@acme")
            .request(json!({"prompt": "p", "schema": {"type": "object",
                "properties": {"k": {"const": "x"}}}}))
            .build();
        let secret = "acme-secret-0123456789";
        let answer = Answer::new(json!({"json": {"k": secret.repeat(40)}}), None);
        let refusal =
            structured(&call, &answer, &Redactor::new(vec![Secret::new(secret)])).unwrap_err();
        assert!(refusal.starts_with("k: "), "{refusal}");
        assert!(!refusal.contains(secret), "{refusal}");
        assert!(refusal.chars().count() <= SCHEMA_REFUSAL_CHARS);
    }

    #[test]
    fn a_contract_is_served_when_its_adapter_and_behaviour_are_the_adapters_or_absent() {
        let text = Identity {
            adapter: "fx-acme-image-v1",
            behavior: r#""1""#,
        };
        let route = |contract: Value| {
            CallBuilder::new("image.generate", "img-a@acme")
                .contract(contract)
                .build()
                .route
                .clone()
        };
        for served in [
            json!({"adapter": "fx-acme-image-v1", "adapter_behavior": "1", "quality": "x"}),
            json!({"adapter": "fx-acme-image-v1"}),
            json!({"adapter_behavior": "1"}),
            json!({"adapter": null, "adapter_behavior": null}),
            json!({}),
            Value::Null,
        ] {
            assert_eq!(contract(&route(served.clone()), &text), Ok(()), "{served}");
        }
        let refusal = "img-a@acme is not a image.generate route this adapter serves";
        for refused in [
            json!({"adapter": "fx-acme-image-v2"}),
            json!({"adapter": 1}),
            json!({"adapter_behavior": 1}),
            json!({"adapter_behavior": "2"}),
            json!([]),
            json!("fx-acme-image-v1"),
        ] {
            assert_eq!(
                contract(&route(refused.clone()), &text),
                Err(refusal.to_string()),
                "{refused}"
            );
        }
    }

    #[test]
    fn before_a_send_the_contract_comes_first_then_the_adapters_own_then_the_request() {
        let identity = Identity {
            adapter: "acme-structured",
            behavior: "1",
        };
        let call = |contract: Value, request: Value| {
            CallBuilder::new("structured.generate", "text-a@acme")
                .contract(contract)
                .request(request)
                .build()
        };
        let own = |call: &CallRequest| match call.route.contract.get("pictures") {
            Some(pictures) if *pictures != "unchanged" => Err(format!(
                "{}: pictures is \"unchanged\" or absent",
                not_served(&call.route)
            )),
            _ => Ok(()),
        };
        let check = |call: &CallRequest| before_send(call, &identity, || own(call));
        let foreign = call(
            json!({"adapter": "acme-tool-loop", "pictures": "x"}),
            json!({}),
        );
        assert_eq!(
            check(&foreign),
            Err("text-a@acme is not a structured.generate route this adapter serves".into())
        );
        let pictures = call(json!({"pictures": "small"}), json!({}));
        assert_eq!(
            check(&pictures),
            Err(concat!(
                "text-a@acme is not a structured.generate route this adapter serves: ",
                r#"pictures is "unchanged" or absent"#
            )
            .into())
        );
        let empty = call(json!({"adapter_behavior": 1}), json!({}));
        assert_eq!(
            check(&empty),
            Err("structured.generate needs prompt".into())
        );
        let fits = call(
            json!({}),
            json!({"prompt": "p", "schema": {"type": "object"}}),
        );
        assert_eq!(check(&fits), Ok(()));
        // A capability FX does not ship has no request check.
        assert_eq!(request("acme.draw", &json!([])), Ok(()));
        assert_eq!(
            request("structured.generate", &json!([])),
            Err("a request for structured.generate is a JSON object".into())
        );
    }

    #[test]
    fn every_route_redacts_with_the_redactor_it_is_given() {
        let secret = "acme-secret-0123456789";
        let redactor = Redactor::new(vec![Secret::new(secret)]);
        let call = CallBuilder::new("structured.generate", "text-a@acme")
            .request(json!({"prompt": "p", "schema": {"type": "object",
                "properties": {"k": {"type": "integer"}}}}))
            .build();
        let answer = Answer::new(json!({"json": {"k": secret.repeat(40)}}), None);
        let refusal = every_route_with(&call, &answer, &redactor).unwrap_err();
        assert!(refusal.starts_with("k: "), "{refusal}");
        assert!(!refusal.contains(secret), "{refusal}");
        assert!(refusal.chars().count() <= SCHEMA_REFUSAL_CHARS);
        // The default redactor knows no key.
        let short = Answer::new(json!({"json": {"k": secret}}), None);
        assert!(every_route(&call, &short).unwrap_err().contains(secret));
        assert!(
            !every_route_with(&call, &short, &redactor)
                .unwrap_err()
                .contains(secret)
        );
        let sound = CallBuilder::new("sound.generate", "sfx-a@acme").build();
        let kind = format!("text/{secret}");
        let refusal = every_route_with(&sound, &answer_audio(&kind), &redactor).unwrap_err();
        assert_eq!(refusal, "requested mp3 but received text/[redacted]");
    }

    fn answer_audio(kind: &str) -> Answer {
        answer("audio", kind, media::MP3_FRAME)
    }

    #[test]
    fn capabilities_without_an_every_route_check_pass() {
        for capability in [
            "agent.turn",
            "video.generate",
            "mesh.generate",
            "mesh.rig",
            "x.y",
        ] {
            let call = CallBuilder::new(capability, "m@acme").build();
            assert_eq!(
                every_route(&call, &Answer::new(json!({"anything": 1}), None)),
                Ok(()),
                "{capability}"
            );
        }
    }

    #[test]
    fn a_kind_in_an_audio_refusal_is_redacted_and_cut() {
        let redactor = Redactor::new(vec![Secret::new("acme-key-0123")]);
        let file = AnsweredFile {
            kind: format!("text/acme-key-0123 {}", "long ".repeat(40)),
            bytes: vec![1],
        };
        let refusal = audio(Some(&file), "Acme", &redactor).unwrap_err();
        assert!(refusal.starts_with("requested mp3 but received text/[redacted] long"));
        assert!(refusal.ends_with('…'));
        assert_eq!(
            audio(None, "Acme", &redactor).unwrap_err(),
            "Acme returned no audio data"
        );
    }

    #[test]
    fn clip_facts_are_read_from_the_clip() {
        let clip = media::mp4(64, 48, 24, 72);
        assert_eq!(
            ClipFacts::of_mp4(&clip),
            Ok(ClipFacts {
                width: 64,
                height: 48,
                duration_seconds: 3.0,
                fps: 24.0
            })
        );
        assert_eq!(
            ClipFacts::of_mp4(&clip).unwrap().to_json(),
            json!({"width": 64, "height": 48, "duration_seconds": 3, "fps": 24})
        );
        assert!(
            ClipFacts::of_mp4(b"not a clip")
                .unwrap_err()
                .starts_with("the clip cannot be read: ")
        );
    }
}
