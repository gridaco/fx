//! Engine-owned inline workflows for the one-shot command (spec/call.md).

#[cfg(unix)]
mod attached;
#[cfg(unix)]
pub mod host;
#[cfg(unix)]
pub(crate) use attached::recover as recover_attached;

#[cfg(not(unix))]
pub mod host {
    pub fn run() -> Result<u8, grida_fx_core::Error> {
        Err(grida_fx_core::Error::usage(
            "hosted calls require Unix sockets",
        ))
    }
}

use super::planning::{amount, working_directory};
use super::run::{INTERRUPTED, StandInSource, start_engine};
use crate::cli::CallArgs;
use crate::print::{labelled, print_json, print_line, shown_path};
use grida_fx_core::Error;
use grida_fx_core::builtins::image_encode::ImageExport;
use grida_fx_core::host::NodeHost;
use grida_fx_core::money::Usd;
use grida_fx_core::plan::{Estimate, output::forecast_document};
use grida_fx_core::project::{
    GenerationCall, GenerationCapability, PlanRequest, Planner, make_call_planner,
};
use grida_fx_core::val::Val;
use grida_fx_runtime::engine::Engine;
use grida_fx_runtime::folder::{new_folder, output_files, same_file};
use grida_fx_runtime::runner::{self, RunError, RunOptions};
use grida_fx_runtime::stderr;
use serde_json::{Map, Number, Value, json};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Runs one managed capability and returns its CLI status.
pub fn run(args: &CallArgs) -> Result<u8, Error> {
    let mut report = Report::default();
    let status = match execute(args, &mut report) {
        Ok(status) => status,
        Err(error) if args.json => {
            report.failure("error", None, &error.message, Value::Null);
            2
        }
        Err(error) => return Err(error),
    };
    if args.json {
        print_json(&report.document(&args.capability, args.stand_in.is_some()));
    } else {
        report.print();
    }
    Ok(status)
}

fn execute(args: &CallArgs, report: &mut Report) -> Result<u8, Error> {
    if args.prompt.trim().is_empty() {
        return Err(Error::usage("--prompt needs non-blank text"));
    }
    if args.fresh && !args.live && args.stand_in.is_none() {
        return Err(Error::usage("--fresh needs --live or --stand-in"));
    }
    let capability = GenerationCapability::from_name(&args.capability)
        .ok_or_else(|| Error::usage("unsupported one-shot capability"))?;
    let inputs = call_inputs(args, capability)?;
    if args.export_format.is_some() {
        if capability != GenerationCapability::Image {
            return Err(Error::usage(
                "--export-format is only available for image.generate",
            ));
        }
        if args
            .output_format
            .as_deref()
            .is_some_and(|format| format != "png")
        {
            return Err(Error::usage(
                "--export-format webp requires PNG output. Omit --output-format or set it to png",
            ));
        }
        report.export = Some(ImageExport::Webp {
            quality: args.export_quality,
        });
    }
    let cwd = working_directory()?;
    let max_usd = args
        .max_usd
        .as_deref()
        .map(|s| amount("--max-usd", s))
        .transpose()?;
    #[cfg(unix)]
    if let Some(session) = crate::attached::current() {
        return attached::execute(
            session,
            args,
            capability,
            &inputs,
            PlanRequest {
                cwd,
                max_usd,
                ..PlanRequest::default()
            },
            report,
        );
    }
    let stand_in = args
        .stand_in
        .as_deref()
        .map(|source| StandInSource::parse(source, &cwd))
        .transpose()?;
    let delivery = args
        .out
        .as_deref()
        .map(|path| Delivery::prepare(&cwd, path))
        .transpose()?;
    let mut host = crate::print::planning_host("", &cwd);
    let request = PlanRequest {
        cwd,
        max_usd,
        builtin_routes: crate::engine::builtin_routes()?,
        ..PlanRequest::default()
    };
    let call = GenerationCall {
        capability,
        route: args.route.as_deref(),
        inputs: &inputs,
        export: report.export,
    };
    let mut planner = make_call_planner(&request, call, &mut host)?;
    if args.route.is_none()
        && !planner
            .project
            .document
            .routes
            .contains_key(&args.capability)
    {
        report.failure(
            "refused",
            Some("no_route"),
            &format!(
                "select a route with --route or set routes.{} in fx.yaml",
                capability.name()
            ),
            Value::Null,
        );
        return Ok(1);
    }
    if args.fresh {
        planner.fresh_id = Some(fresh_id()?);
    }
    let prepared =
        crate::models::prepare(&mut planner, &mut host, None, false, stand_in.is_none())?;
    let runtime = crate::engine::runtime()?;
    let engine = start_engine(&runtime, &planner, args.live, stand_in, prepared.settings)?;
    let ran = run_prepared(
        args,
        &engine,
        &mut planner,
        &mut host,
        prepared.facts,
        delivery,
        report,
    );
    crate::engine::shutdown(&runtime, &engine);
    ran
}

fn call_inputs(
    args: &CallArgs,
    capability: GenerationCapability,
) -> Result<Map<String, Value>, Error> {
    let mut inputs = Map::from_iter([("prompt".into(), Value::from(args.prompt.as_str()))]);
    for (name, flag, value, allowed) in [
        (
            "system",
            "--system",
            args.system.as_deref(),
            GenerationCapability::Text,
        ),
        (
            "background",
            "--background",
            args.background.as_deref(),
            GenerationCapability::Image,
        ),
        (
            "size",
            "--size",
            args.size.as_deref(),
            GenerationCapability::Image,
        ),
        (
            "output_format",
            "--output-format",
            args.output_format.as_deref(),
            GenerationCapability::Image,
        ),
        (
            "resolution",
            "--resolution",
            args.resolution.as_deref(),
            GenerationCapability::Video,
        ),
        (
            "aspect_ratio",
            "--aspect-ratio",
            args.aspect_ratio.as_deref(),
            GenerationCapability::Video,
        ),
    ] {
        if let Some(value) = value {
            if capability != allowed {
                return Err(Error::usage(format!(
                    "{flag} is only available for {}",
                    allowed.name()
                )));
            }
            inputs.insert(name.into(), Value::from(value));
        }
    }
    if let Some(duration) = args.duration {
        if capability != GenerationCapability::Video {
            return Err(Error::usage(
                "--duration is only available for video.generate",
            ));
        }
        let duration = Number::from_f64(duration)
            .filter(|_| duration > 0.0)
            .ok_or_else(|| Error::usage("--duration needs a positive number of seconds"))?;
        inputs.insert("duration".into(), Value::Number(duration));
    }
    grida_fx_providers::wire::parse_size(inputs.get("size"))
        .map_err(|message| Error::usage(format!("--{message}")))?;
    Ok(inputs)
}

pub(crate) fn fresh_id() -> Result<String, Error> {
    let mut random = [0_u8; 16];
    getrandom::fill(&mut random)
        .map_err(|_| Error::internal("cannot create a fresh call identity"))?;
    Ok(random.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn run_prepared(
    args: &CallArgs,
    engine: &Arc<Engine>,
    planner: &mut Planner,
    host: &mut dyn NodeHost,
    resolved_models: Value,
    delivery: Option<Delivery>,
    report: &mut Report,
) -> Result<u8, Error> {
    let capability = GenerationCapability::from_name(&args.capability)
        .ok_or_else(|| Error::usage("unsupported one-shot capability"))?;
    let plan = crate::engine::plan(engine, planner, host)?;
    report.route = plan
        .expansion
        .ordered()
        .find_map(|instance| instance.routes.get(&args.capability))
        .map(|route| route.id());
    report.forecast = Some(plan.estimate());
    report.ceiling = plan.ceiling;
    if let Some(message) = runner::refused(&plan, engine.live, &engine.adapters.plan_providers()) {
        report.failure("refused", None, &message, Value::Null);
        return Ok(1);
    }
    if args.dry_run {
        report.status = "planned";
        return Ok(0);
    }
    if args.live && report.ceiling.is_none() {
        report.ceiling = Some(Usd::ZERO);
    }
    let runs = planner.project.runs_dir();
    let id = &planner.workflow.workflow.id;
    let cwd = planner.cwd.clone();
    let folder = new_folder(&runs, id)
        .map_err(|error| Error::io(&shown_path(&runs.join(id), &cwd), &error))?;
    let label = shown_path(&folder, &cwd);
    let options = RunOptions {
        attempt: None,
        folder: folder.clone(),
        label: label.clone(),
        resolved_models: resolved_models["routes"]
            .as_array()
            .filter(|routes| !routes.is_empty())
            .map(|_| resolved_models.clone()),
        ..RunOptions::default()
    };
    let ran =
        runner::run_with_control_ready(Arc::clone(engine), planner, host, plan, options, |ready| {
            crate::interrupt::runner_started();
            report.run = Some(label.clone());
            report.invocation = Some(ready.invocation_id.clone());
            stderr::line(format_args!("run       {label}"));
            stderr::line(format_args!("invocation {}", ready.invocation_id));
            stderr::line(if ready.control_available {
                "control   available"
            } else {
                "control   unavailable"
            });
        });
    crate::interrupt::runner_ended();
    if ran.is_err() {
        let _ = fs::remove_dir(&folder);
    }
    let outcome = match ran {
        Ok(outcome) => outcome,
        Err(RunError::Refused(message)) => {
            report.failure("refused", None, &message, Value::Null);
            return Ok(1);
        }
        Err(RunError::Fatal(error)) => return Err(error),
    };
    report.charged = Some(outcome.charged);
    if outcome.cancelled {
        report.status = "cancelled";
        return Ok(INTERRUPTED);
    }
    let recorded = super::read_log(&folder, &label, true)?;
    report.read_execution(&recorded);
    if !outcome.ok {
        if report.error.is_null() {
            let reason = outcome
                .stopped
                .as_deref()
                .unwrap_or("the run did not complete");
            report.failure("failed", None, reason, Value::Null);
        }
        return Ok(1);
    }
    let name = capability.output();
    let Some((path, digest, kind)) = outcome.outputs.get(name).and_then(|value| {
        let Val::File(file) = value else { return None };
        output_files(name, value)
            .into_iter()
            .next()
            .map(|(path, digest)| (path, digest, file.kind.clone()))
    }) else {
        report.failure(
            "failed",
            Some("missing_output"),
            match capability {
                GenerationCapability::Image => "the run did not produce an image",
                GenerationCapability::Video => "the run did not produce a video",
                GenerationCapability::Text => "the run did not produce a text file",
            },
            Value::Null,
        );
        return Ok(1);
    };
    report.media_kind = Some(kind);
    if capability == GenerationCapability::Video
        && let Some(event) = recorded
            .iter()
            .rev()
            .find(|event| super::event_name(event) == Some("node_finished"))
    {
        report.data = Some(json!({ "facts": video_facts(&event["facts"]) }));
    }
    let artifact = folder.join(path);
    let artifact_label = shown_path(&artifact, &cwd);
    report.artifact = Some(artifact_label.clone());
    if let Some(delivery) = delivery {
        match delivery.publish(&artifact, &digest) {
            Ok(output) => report.output = Some(output),
            Err(error) => {
                report.failure(
                    "failed",
                    Some("delivery_failed"),
                    &error.message,
                    Value::Null,
                );
                return Ok(1);
            }
        }
    } else {
        report.output = Some(artifact_label);
    }
    report.status = "ok";
    Ok(0)
}

/// A destination checked before the call, with no-clobber publication after success.
struct Delivery {
    requested: PathBuf,
    target: PathBuf,
    label: String,
}

impl Delivery {
    fn prepare(cwd: &Path, typed: &Path) -> Result<Self, Error> {
        let delivery = Self::validate(cwd, typed)?;
        let parent = delivery
            .target
            .parent()
            .expect("canonical destination parent");
        crate::interrupt::with_delivery_staging(parent, tempfile::NamedTempFile::close)
            .map_err(|error| Error::io(&delivery.label, &error))?;
        Ok(delivery)
    }

    fn validate(cwd: &Path, typed: &Path) -> Result<Self, Error> {
        let label = typed
            .to_str()
            .ok_or_else(|| Error::usage("--out needs a UTF-8 file path"))?
            .to_owned();
        if matches!(label.rsplit('/').next(), Some("" | "." | "..")) {
            return Err(Error::usage("--out needs a file path"));
        }
        let requested = cwd.join(typed);
        let name = requested
            .file_name()
            .ok_or_else(|| Error::usage("--out needs a file path"))?;
        let parent = fs::canonicalize(requested.parent().expect("absolute file path has a parent"))
            .map_err(|error| Error::io(&label, &error))?;
        let target = parent.join(name);
        match fs::symlink_metadata(&target) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(Error::io(&label, &error)),
            Ok(_) => return Err(Error::usage(format!("{label}: output already exists"))),
        }
        Ok(Self {
            requested,
            target,
            label,
        })
    }

    fn publish(self, artifact: &Path, digest: &str) -> Result<String, Error> {
        let io_error = |error: std::io::Error| Error::io(&self.label, &error);
        let bytes = fs::read(artifact).map_err(io_error)?;
        if grida_fx_core::value::file_digest(&bytes) != digest {
            return Err(Error::internal(
                "the recorded file does not match its digest",
            ));
        }
        let parent = self
            .target
            .parent()
            .expect("canonical output path has a parent");
        let requested_parent = self
            .requested
            .parent()
            .expect("absolute file path has a parent");
        crate::interrupt::with_delivery_staging(parent, |mut staged| {
            staged.write_all(&bytes)?;
            staged.as_file().sync_all()?;
            if fs::canonicalize(requested_parent)? != parent {
                return Err(io::Error::other("output parent changed during the run"));
            }
            let published = staged
                .persist_noclobber(&self.target)
                .map_err(|error| error.error)?;
            if !same_file(&published, &self.requested) {
                return Err(io::Error::other("output path changed during publication"));
            }
            Ok(())
        })
        .map_err(io_error)?;
        Ok(self.label)
    }
}

#[derive(Default)]
struct Report {
    status: &'static str,
    route: Option<String>,
    cache: Option<&'static str>,
    run: Option<String>,
    invocation: Option<String>,
    artifact: Option<String>,
    output: Option<String>,
    operation: Option<String>,
    media_kind: Option<String>,
    export: Option<ImageExport>,
    data: Option<Value>,
    charged: Option<Usd>,
    ceiling: Option<Usd>,
    forecast: Option<Estimate>,
    error: Value,
}

impl Report {
    fn failure(
        &mut self,
        status: &'static str,
        code: Option<&str>,
        message: &str,
        diagnostic: Value,
    ) {
        self.status = status;
        self.error = json!({ "code": code, "message": message, "diagnostic": diagnostic });
    }

    fn read_execution(&mut self, events: &[Value]) {
        for event in events {
            match super::event_name(event) {
                Some("call") => {
                    self.cache = event["cached"]
                        .as_bool()
                        .map(|cached| if cached { "call" } else { "miss" })
                }
                Some("node_finished") if event["id"] == "generate#1" && event["cache"] == "hit" => {
                    self.cache = Some("step")
                }
                Some("node_failed") => self.failure(
                    "failed",
                    super::text(event, "code"),
                    super::text(event, "error").unwrap_or("the generation step failed"),
                    event["diagnostic"].clone(),
                ),
                _ => {}
            }
        }
    }

    fn document(&self, capability: &str, stand_in: bool) -> Value {
        let mut document = json!({
            "kind": "fx-call-result-v1",
            "status": self.status,
            "capability": capability,
            "route": self.route,
            "cache": self.cache,
            "run": self.run,
            "invocation_id": self.invocation,
            "artifact": self.artifact,
            "output": self.output,
            "charged_usd": self.charged.map(Usd::to_value),
            "ceiling_usd": self.ceiling.map(Usd::to_value),
            "forecast": self.forecast.map(|estimate| {
                let mut value = forecast_document(estimate.low, estimate.high, estimate.unpriced_calls);
                value["unpriced_calls"] = Value::from(estimate.unpriced_calls);
                value
            }),
            "stand_in": stand_in,
            "error": self.error,
        });
        if let Some(operation) = &self.operation {
            document["operation_id"] = Value::from(operation.as_str());
        }
        if let Some(kind) = &self.media_kind {
            document["media_kind"] = Value::from(kind.as_str());
        }
        if let Some(export) = self.export {
            document["export"] = json!(export);
        }
        if let Some(data) = &self.data {
            document["data"] = data.clone();
        }
        document
    }

    fn print(&self) {
        if let Some(operation) = &self.operation {
            print_line(&labelled("operation", operation));
        }
        if let Some(route) = &self.route {
            print_line(&labelled("route", route));
        }
        if let Some(cache) = self.cache {
            print_line(&labelled("cache", cache));
        }
        if let Some(estimate) = self.forecast.filter(|_| self.status == "planned") {
            let range = format!(
                "{} to {}",
                estimate.low.dollars_2(),
                estimate.high.dollars_2()
            );
            let forecast = if estimate.unpriced_calls == 0 {
                range
            } else {
                format!("{range} known, {} unpriced", estimate.unpriced_calls)
            };
            print_line(&labelled("forecast", &forecast));
            if let Some(ceiling) = self.ceiling {
                print_line(&labelled("ceiling", &ceiling.dollars_2()));
            }
        }
        if let Some(ImageExport::Webp { quality }) = self.export {
            let mode = quality.map_or_else(|| "lossless".to_owned(), |q| format!("quality {q}"));
            print_line(&labelled(
                "export",
                &format!("image/png -> image/webp (local, {mode})"),
            ));
        }
        if let Some(error) = self.error["message"].as_str() {
            print_line(&labelled(self.status, error));
        } else {
            print_line(&labelled("result", self.status));
        }
        if let Some(charged) = self.charged {
            print_line(&labelled("booked", &charged.dollars_2()));
        }
        if let Some(output) = &self.output {
            print_line(&labelled("output", output));
        } else if let Some(artifact) = &self.artifact {
            print_line(&labelled("artifact", artifact));
        }
    }
}

/// The video result's probed facts, excluding runner accounting and cache fields.
fn video_facts(facts: &Value) -> Map<String, Value> {
    ["width", "height", "duration_seconds", "fps"]
        .into_iter()
        .filter_map(|name| facts.get(name).map(|value| (name.into(), value.clone())))
        .collect()
}
