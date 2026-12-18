//! Binding-specific constraints for video generation.

use super::{PriceUnit, Route};
use crate::money::Units;
use grida_fx_protocol::{AdapterDiagnostic, DiagnosticPhase, DiagnosticSource};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::fmt;

/// Published limits on the options of one video binding.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct VideoLimits {
    #[serde(skip_serializing_if = "Option::is_none")]
    model_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    min_duration: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_duration: Option<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    durations: Vec<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    resolutions: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    aspect_ratios: Vec<String>,
}

impl VideoLimits {
    pub(super) fn read(value: &Value, at: &str) -> Result<Self, String> {
        // JSON Schema accepts integral numbers such as 3.0. Normalize their representation
        // before decoding the typed, already schema-checked options.
        let mut normalized = value.clone();
        let normalize_duration = |value: &mut Value| {
            if let Some(seconds) = whole_duration(value) {
                *value = Value::from(seconds);
            }
        };
        for field in ["min_duration", "max_duration"] {
            if let Some(value) = normalized.get_mut(field) {
                normalize_duration(value);
            }
        }
        if let Some(durations) = normalized
            .get_mut("durations")
            .and_then(Value::as_array_mut)
        {
            durations.iter_mut().for_each(normalize_duration);
        }
        let limits: Self =
            serde_json::from_value(normalized).map_err(|error| format!("{at}: {error}"))?;
        if let (Some(min), Some(max)) = (limits.min_duration, limits.max_duration)
            && min > max
        {
            return Err(format!("{at}: min_duration exceeds max_duration"));
        }
        Ok(limits)
    }
}

/// A concrete video binding cannot accept the option named by `field`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct VideoInputError {
    field: &'static str,
    message: String,
}

impl VideoInputError {
    /// The request member that was refused.
    pub fn field(&self) -> &'static str {
        self.field
    }

    /// The typed diagnostic shared by plans, calls, and run records.
    pub fn diagnostic(&self) -> AdapterDiagnostic {
        let mut diagnostic =
            AdapterDiagnostic::new(DiagnosticSource::Engine, DiagnosticPhase::Validate);
        diagnostic.code = Some("invalid_input".into());
        diagnostic.field = Some(self.field.into());
        diagnostic
    }
}

impl fmt::Display for VideoInputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for VideoInputError {}

/// The prompt accepted by the installed OpenRouter video contract.
pub fn openrouter_video_prompt(value: &Value) -> Result<&str, VideoInputError> {
    const MAX_PROMPT_BYTES: usize = 8 * 1024;
    let refuse = |message: &str| VideoInputError {
        field: "prompt",
        message: message.into(),
    };
    let prompt = value
        .as_str()
        .filter(|prompt| !prompt.trim().is_empty())
        .ok_or_else(|| refuse("OpenRouter text-to-video requires a nonblank prompt."))?;
    if prompt.len() > MAX_PROMPT_BYTES {
        return Err(refuse(
            "OpenRouter text-to-video supports prompts up to 8192 UTF-8 bytes.",
        ));
    }
    Ok(prompt)
}

impl Route {
    /// Checks supplied options against this binding's declarations. Absent and null values leave
    /// the option to the route default, which was checked when the table was read.
    pub fn validate_video_inputs(
        &self,
        inputs: &Map<String, Value>,
    ) -> Result<(), VideoInputError> {
        let input = |field| inputs.get(field).filter(|value| !value.is_null());
        if self.uses_openrouter_video() {
            if let Some(prompt) = inputs.get("prompt") {
                openrouter_video_prompt(prompt)?;
            }
            for field in ["first_frame", "last_frame"] {
                if input(field).is_some() {
                    return Err(VideoInputError {
                        field,
                        message: "OpenRouter text-to-video takes no reference frames.".into(),
                    });
                }
            }
            let sent_options = |value: &Value| match value {
                Value::Object(providers) => providers.get("openrouter").is_some_and(|options| {
                    !options.is_null()
                        && options
                            .as_object()
                            .is_none_or(|options| !options.is_empty())
                }),
                value => !value.is_null(),
            };
            if input("provider_options").is_some_and(sent_options)
                || self
                    .contract
                    .get("provider_options")
                    .is_some_and(sent_options)
            {
                return Err(VideoInputError {
                    field: "provider_options",
                    message: "OpenRouter text-to-video takes no provider_options.".into(),
                });
            }
        }
        self.validate_video_limits(inputs)?;
        self.validate_priced_video_duration(input("duration"))
    }

    fn validate_video_limits(&self, inputs: &Map<String, Value>) -> Result<(), VideoInputError> {
        let input = |field| inputs.get(field).filter(|value| !value.is_null());
        let Some(limits) = &self.video_limits else {
            return Ok(());
        };
        let refuse = |field, allowed: String| VideoInputError {
            field,
            message: format!(
                "{} supports {allowed}.",
                limits.model_label.clone().unwrap_or_else(|| self.id()),
            ),
        };
        if let Some(value) = input("duration") {
            let seconds = whole_duration(value);
            if let (Some(min), Some(max)) = (limits.min_duration, limits.max_duration)
                && !seconds.is_some_and(|seconds| (min..=max).contains(&seconds))
            {
                return Err(refuse(
                    "duration",
                    format!("durations from {min} to {max} seconds"),
                ));
            }
            if !limits.durations.is_empty()
                && !seconds.is_some_and(|seconds| limits.durations.contains(&seconds))
            {
                let values: Vec<_> = limits.durations.iter().map(u32::to_string).collect();
                return Err(refuse(
                    "duration",
                    format!("durations of {} seconds", values.join(", ")),
                ));
            }
        }
        for (field, label, options) in [
            ("resolution", "resolutions", &limits.resolutions),
            ("aspect_ratio", "aspect ratios", &limits.aspect_ratios),
        ] {
            if !options.is_empty()
                && let Some(value) = input(field)
                && !options
                    .iter()
                    .any(|option| Some(option.as_str()) == value.as_str())
            {
                return Err(refuse(field, format!("{label} {}", options.join(", "))));
            }
        }
        Ok(())
    }

    pub(super) fn video_default(&self, field: &str) -> Option<&Value> {
        if !self.uses_openrouter_video() {
            return None;
        }
        self.contract.get("video_defaults")?.get(field)
    }

    pub(super) fn check_video_defaults(&self, at: &str) -> Result<(), String> {
        if !self.uses_openrouter_video() {
            return Ok(());
        }
        if let Some(priced) = self.openrouter_video_priced_units()
            && let Some(limits) = &self.video_limits
            && let Some(max_duration) = limits
                .max_duration
                .or_else(|| limits.durations.iter().copied().max())
            && exceeds_priced_duration(max_duration, priced)
        {
            return Err(format!(
                "{at}.price.max_units must cover the declared video duration of {max_duration} seconds"
            ));
        }
        let Some(defaults) = self
            .contract
            .get("video_defaults")
            .and_then(Value::as_object)
        else {
            return Ok(());
        };
        let at = format!("{at}.contract.video_defaults");
        self.validate_video_limits(defaults)
            .and_then(|()| self.validate_priced_video_duration(defaults.get("duration")))
            .map_err(|error| format!("{at}.{}: {error}", error.field()))
    }

    fn uses_openrouter_video(&self) -> bool {
        self.capability == "video.generate"
            && self.provider == "openrouter"
            && self.contract["adapter"] == "openrouter-video"
    }

    fn openrouter_video_priced_units(&self) -> Option<Units> {
        if self.uses_openrouter_video() && self.price.unit == PriceUnit::Second {
            self.price.max_units
        } else {
            None
        }
    }

    fn validate_priced_video_duration(
        &self,
        duration: Option<&Value>,
    ) -> Result<(), VideoInputError> {
        if let Some(priced) = self.openrouter_video_priced_units()
            && let Some(seconds) = duration.and_then(whole_duration)
            && exceeds_priced_duration(seconds, priced)
        {
            return Err(VideoInputError {
                field: "duration",
                message: format!(
                    "{} has a per-second price that does not cover {seconds} seconds.",
                    self.id()
                ),
            });
        }
        Ok(())
    }
}

fn exceeds_priced_duration(seconds: u32, priced: Units) -> bool {
    let units = Units::whole(u64::from(seconds));
    units.min(priced) != units
}

fn whole_duration(value: &Value) -> Option<u32> {
    let seconds = value.as_f64()?;
    ((1.0..=f64::from(u32::MAX)).contains(&seconds) && seconds.fract() == 0.0)
        .then_some(seconds as u32)
}

#[cfg(test)]
mod tests {
    use crate::money::Usd;
    use crate::routes::RouteTable;
    use crate::val::Val;
    use indexmap::IndexMap;
    use serde_json::json;

    #[test]
    fn authored_video_metadata_matches_the_routes_schema() {
        let read = |limits, defaults| {
            RouteTable::from_document(
                &json!({"fx": "routes/v1", "routes": [{
                    "capability": "video.generate", "route": "clip-a@acme",
                    "video_limits": limits, "contract": {"video_defaults": defaults},
                }]}),
                "video routes",
            )
        };
        for limits in [
            json!({}),
            json!({"min_duration": 3}),
            json!({"max_duration": null}),
            json!({"min_duration": 0, "max_duration": 9}),
            json!({"min_duration": 10, "max_duration": 3}),
            json!({"min_duration": 3, "max_duration": 9, "durations": [3, 9]}),
            json!({"durations": [3, 3]}),
            json!({"resolutions": []}),
            json!({"aspect_ratios": ["16:9", ""]}),
            json!({"model_label": ""}),
        ] {
            assert!(
                read(limits.clone(), json!({"duration": 3}))
                    .unwrap_err()
                    .to_string()
                    .contains("video_limits"),
                "{limits}"
            );
        }
        for defaults in [
            json!({}),
            json!(null),
            json!([]),
            json!({"duration": 0}),
            json!({"duration": 3.5}),
            json!({"resolution": ""}),
            json!({"aspect_ratio": false}),
            json!({"callback_url": "anything"}),
        ] {
            assert!(
                read(json!({"resolutions": ["720p"]}), defaults.clone())
                    .unwrap_err()
                    .to_string()
                    .contains("video_defaults"),
                "{defaults}"
            );
        }
        assert!(
            read(
                json!({"durations": [3.0, 5.0], "resolutions": ["720p"]}),
                json!({"duration": 3.0, "resolution": "720p"})
            )
            .is_ok()
        );
    }

    #[test]
    fn a_named_openrouter_price_cannot_truncate_the_video_duration() {
        let base = json!({
            "capability": "video.generate", "route": "clip-a@openrouter",
            "price": {"usd": 1, "unit": "second", "max_units": 8},
            "video_limits": {"durations": [4, 6, 8]},
            "contract": {"adapter": "openrouter-video", "video_defaults": {"duration": 4}},
        });
        let read = |entries| {
            RouteTable::from_document(
                &json!({"fx": "routes/v1", "routes": entries}),
                "video routes",
            )
        };
        let extension = |price| {
            json!({
                "capability": "video.generate", "route": "clip-b@openrouter",
                "extends": "clip-a@openrouter", "price": price,
            })
        };
        let insufficient = extension(json!({"usd": 1, "unit": "second", "max_units": 6}));
        assert!(
            read(vec![base.clone(), insufficient])
                .unwrap_err()
                .to_string()
                .contains("price.max_units must cover the declared video duration of 8 seconds")
        );
        for price in [
            json!(null),
            json!({"cap_usd": 9}),
            json!({"usd": 1, "unit": "second", "max_units": 9}),
        ] {
            assert!(read(vec![base.clone(), extension(price)]).is_ok());
        }

        let mut no_limits = base;
        no_limits.as_object_mut().unwrap().remove("video_limits");
        let table = read(vec![no_limits.clone()]).unwrap();
        let route = &table.entries[0];
        let input = |duration| json!({"duration": duration}).as_object().unwrap().clone();
        assert!(route.validate_video_inputs(&input(8)).is_ok());
        assert_eq!(
            route.validate_video_inputs(&input(9)).unwrap_err().field(),
            "duration"
        );

        no_limits["contract"]["video_defaults"]["duration"] = json!(9);
        assert!(
            read(vec![no_limits])
                .unwrap_err()
                .to_string()
                .contains("video_defaults.duration")
        );
    }

    #[test]
    fn video_limits_round_trip_and_defaults_price_the_binding() {
        let entry = json!({
            "capability": "video.generate", "route": "clip-a@openrouter",
            "video_limits": {"model_label": "Clip A", "min_duration": 3, "max_duration": 15,
                             "resolutions": ["720p", "1080p"], "aspect_ratios": ["16:9", "9:16"]},
            "contract": {"adapter": "openrouter-video", "video_defaults": {"duration": 5, "resolution": "720p", "aspect_ratio": "16:9"}},
            "price": {"low_usd": 0.1, "high_usd": 0.2, "unit": "second", "max_units": 15,
                      "by": "resolution", "tiers": {"720p": {"low_usd": 0.1, "high_usd": 0.1}}},
        });
        let read = |entry| {
            RouteTable::from_document(
                &json!({"fx": "routes/v1", "routes": [entry]}),
                "video routes",
            )
        };
        let catalog = read(entry.clone()).unwrap();
        let route = &catalog.entries[0];
        assert_eq!(json!(route.video_limits), entry["video_limits"]);
        for duration in [3.0, 15.0] {
            assert!(
                route
                    .validate_video_inputs(json!({"duration": duration}).as_object().unwrap())
                    .is_ok()
            );
        }
        for (inputs, field) in [
            (json!({"duration": 1}), "duration"),
            (json!({"duration": 3.5}), "duration"),
            (json!({"resolution": "480p"}), "resolution"),
            (json!({"aspect_ratio": "1:1"}), "aspect_ratio"),
        ] {
            let error = route
                .validate_video_inputs(inputs.as_object().unwrap())
                .unwrap_err();
            assert_eq!(error.field(), field);
            assert!(error.to_string().starts_with("Clip A supports"));
        }
        let (low, high) = route.cost(&IndexMap::new());
        assert_eq!((low, high), (Usd(500_000), Usd(500_000)));
        let mut other = entry.clone();
        other["route"] = json!("clip-a@acme");
        other["contract"].as_object_mut().unwrap().remove("adapter");
        assert_eq!(
            read(other).unwrap().entries[0].cost(&IndexMap::new()),
            (Usd::ZERO, Usd(3_000_000))
        );
        let pending = IndexMap::from([(
            "duration".into(),
            Val::Pending(Box::new(crate::val::Pending::of("upstream", None))),
        )]);
        assert_eq!(route.cost(&pending), (Usd::ZERO, Usd(1_500_000)));

        let mut invalid = entry.clone();
        invalid["contract"]["video_defaults"]["duration"] = json!(1);
        assert!(
            read(invalid)
                .unwrap_err()
                .to_string()
                .contains("video_defaults.duration")
        );
        let mut relaxed = entry;
        relaxed["video_limits"]["min_duration"] = json!(2);
        assert_eq!(
            route.fingerprint(),
            read(relaxed).unwrap().entries[0].fingerprint()
        );
    }
}
