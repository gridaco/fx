//! Duration admission for existing hosted video bindings, using pinned Models facts.

use crate::routes::Route;
use grida_fx_protocol::{AdapterDiagnostic, DiagnosticPhase, DiagnosticSource};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::LazyLock;

#[derive(Deserialize)]
struct Fact {
    label: String,
    duration: Durations,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Durations {
    Set {
        #[serde(rename = "enum")]
        values: Vec<u32>,
    },
    Range {
        minimum: u32,
        maximum: u32,
    },
}

static FACTS: LazyLock<BTreeMap<String, Fact>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("video_durations.json"))
        .expect("the bundled video duration facts are valid")
});

/// Validate an explicit duration on a covered, already admitted application binding.
/// Omission, unknown bindings and other adapters keep their existing rules.
pub fn validate(route: &Route, seconds: Option<f64>) -> Result<(), String> {
    let Some(seconds) = seconds else {
        return Ok(());
    };
    if route.capability != "video.generate"
        || route.contract["adapter"] != "host#adapter"
        || route.canonical_model() != route.model
    {
        return Ok(());
    }
    let Some(fact) = FACTS.get(&route.id()) else {
        return Ok(());
    };
    let label = &fact.label;
    match &fact.duration {
        Durations::Set { values } => {
            if values.iter().any(|&value| seconds == f64::from(value)) {
                return Ok(());
            }
            let allowed: Vec<_> = values.iter().map(u32::to_string).collect();
            Err(format!(
                "{label} supports durations of {} seconds.",
                allowed.join(", ")
            ))
        }
        Durations::Range { minimum, maximum } => {
            if !(f64::from(*minimum)..=f64::from(*maximum)).contains(&seconds) {
                return Err(format!(
                    "{label} supports durations from {minimum} to {maximum} seconds."
                ));
            }
            if seconds.fract() != 0.0 {
                return Err(format!("{label} requires a whole number of seconds."));
            }
            Ok(())
        }
    }
}

/// Evidence for a duration ruled out before generation.
pub fn diagnostic() -> AdapterDiagnostic {
    let mut diagnostic =
        AdapterDiagnostic::new(DiagnosticSource::Engine, DiagnosticPhase::Validate);
    diagnostic.code = Some("invalid_input".into());
    diagnostic.field = Some("duration".into());
    diagnostic
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routes::RouteTable;
    use serde_json::json;

    fn route(selector: &str, adapter: &str) -> Route {
        let routes = RouteTable::from_document(
            &json!({"fx":"routes/v1","routes":[{
                "capability":"video.generate", "route":selector, "contract":{"adapter":adapter},
            }]}),
            "video routes",
        )
        .unwrap();
        routes.resolve("video.generate", selector).unwrap().clone()
    }

    #[test]
    fn hosted_video_duration_uses_the_exact_models_binding() {
        let omni = "google/gemini-omni-1.2-flash@openrouter";
        let hosted = route(omni, "host#adapter");
        for duration in [None, Some(3.0), Some(15.0)] {
            assert!(validate(&hosted, duration).is_ok());
        }
        for seconds in [1.0, 3.5, 16.0] {
            assert!(validate(&hosted, Some(seconds)).is_err());
        }
        let veo = route("google/veo-3.1@openrouter", "host#adapter");
        assert!(validate(&veo, Some(4.0)).is_ok());
        assert!(validate(&veo, Some(5.0)).is_err());
        for other in [
            route(omni, "unrelated-adapter"),
            route("google/gemini-omni-1.2-flash@acme", "host#adapter"),
            route("clip-a@openrouter", "host#adapter"),
        ] {
            assert!(validate(&other, Some(1.0)).is_ok());
        }
    }
}
