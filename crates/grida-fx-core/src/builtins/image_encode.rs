//! Settings shared by authored and inline local image encoding (spec/image-encode.md).

use crate::spec::Shape;
use crate::val::{PendingKind, Val};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

/// Local export is separate from a provider's image request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "format", rename_all = "lowercase", deny_unknown_fields)]
pub enum ImageExport {
    Webp {
        #[serde(skip_serializing_if = "Option::is_none")]
        quality: Option<u8>,
    },
}

/// Check the concrete values as soon as they resolve, including during expansion.
/// The ordinary input check handles the promised kinds of pending image outputs.
pub fn validate(values: &IndexMap<String, Val>) -> Result<Option<u8>, String> {
    match values.get("image") {
        Some(Val::File(image)) if image.kind != "image/png" => {
            return Err(format!("image.encode needs image/png, got {}", image.kind));
        }
        Some(Val::Pending(pending)) => match &pending.kind {
            Some(PendingKind::Text | PendingKind::Outputs(_) | PendingKind::DeclaredOutputs(_)) => {
                return Err("image.encode needs one PNG file".into());
            }
            Some(PendingKind::Declared(port))
                if port.shape != Shape::One
                    || !matches!(port.kind.as_str(), "file" | "image" | "image/png" | "value") =>
            {
                return Err(format!(
                    "image.encode needs image/png, got {}",
                    port.notation()
                ));
            }
            _ => {}
        },
        None | Some(Val::File(_) | Val::Missing | Val::Null | Val::Failed(_)) => {}
        _ => return Err("image.encode needs one PNG file".into()),
    }
    match values.get("format") {
        Some(Val::Str(format)) if format == "webp" => {}
        None | Some(Val::Pending(_) | Val::Failed(_)) => {}
        _ => return Err("image.encode format must be webp".into()),
    }
    match values.get("quality") {
        None | Some(Val::Pending(_) | Val::Failed(_)) => Ok(None),
        Some(Val::Number(q)) if q.fract() == 0.0 && (0.0..=100.0).contains(q) => Ok(Some(*q as u8)),
        _ => Err("image.encode quality must be an integer from 0 to 100".into()),
    }
}
