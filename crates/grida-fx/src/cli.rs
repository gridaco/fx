//! The command line (conformance/README.md, "The command line the cases use" and "Exit
//! status").
//!
//! Exit status: 0 success; 1 the command read everything and refused or stopped (planning
//! problems, a stale fx.lock, a missing tool in `doctor`, a run refused before it started, a run
//! that is not ok, an output `--deliver` could not find, files `inspect --verify` found changed);
//! 2 unreadable or invalid input and usage errors (clap's own errors exit 2 too); 130 a command
//! that was interrupted (Ctrl-C or SIGTERM). An [`grida_fx_core::Error`] prints `grida-fx:
//! <message>` on stderr. Results, and the refusals that are part of a run's story (`refused: …`,
//! `missing …`), go to stdout. The run verbs (`run`, `reroll`, `pick`, `takes`, `jobs`,
//! `project`, `inspect`) are in [`crate::verbs`].
//!
//! The planning verbs (`plan`, `expand`, `identity`, `price`) and `run` take workflow input flags
//! after their own options; [`crate::args::split_plan_args`] separates the two before clap sees
//! them.
//!
//! `run --live` reads provider keys from the environment, the planning project's `.env`, or
//! Grida's credential store for eligible providers (spec/providers.md §1;
//! [`crate::engine::adapters_for`]); `doctor` says which are present and where they came from.
//!
//! As with Python's argparse, a repeated option takes its last value (`--max-usd 1
//! --max-usd 2` is a ceiling of $2; `--check --check` is `--check`); repeatable options
//! (`--inputs`, `--routes`, `--arg`, `--same`, `--deliver`) still collect every value.
//! `--max-usd`, `--yes-up-to` and `pick`'s take accept a negative number as their value, so FX's
//! own message refuses it.
//!
//! Once the command line is parsed, SIGINT and SIGTERM are taken by [`crate::interrupt`] for the
//! whole command, so an interrupted command ends the node hosts it started; when the command ends
//! any host still running is ended with its process group.
//!
//! A verb runs on a thread of its own with a [`VERB_STACK`] stack: expansion, expressions and
//! values recurse as deep as the documents nest, and the main thread's few megabytes overflow on a
//! long chain of steps. The verb's exit status is the command's; a panic in it stays a panic. That
//! thread is never a runtime thread: the verbs that plan or run start the engine's runtime
//! ([`crate::engine`]) and wait on it from there.

use crate::args::split_plan_args;
use crate::invoker::{self, Invoker};
use crate::print::print_error;
use crate::verbs;
use crate::verbs::planning::PlanVerb;
use clap::{Args, CommandFactory, FromArgMatches, Parser, Subcommand};
use grida_fx_core::Error;
use std::ffi::OsString;
use std::process::ExitCode;

/// `grida-fx`.
#[derive(Debug, Parser)]
#[command(
    name = "grida-fx",
    version,
    about = "Plan and run FX workflows.",
    args_override_self = true
)]
pub struct Cli {
    #[command(subcommand)]
    pub verb: Verb,
}

/// The verbs.
#[derive(Debug, Subcommand)]
pub enum Verb {
    /// initialize a project without starting services or executing workflows
    Init(InitArgs),
    /// install an editable template in a new project folder
    Add(AddArgs),
    /// start the project FX service; workflow execution remains independent
    Start(StartArgs),
    /// show the project service status and verified URL
    Status(StatusArgs),
    /// stop the project service without stopping workflow runs
    Stop(ServiceArgs),
    /// read the latest project service log lines
    Logs(LogsArgs),
    /// expand, check and price a workflow; never spends
    Plan(PlanCommandArgs),
    /// the expanded graph, as JSON
    Expand(PlanArgs),
    /// each instance's identity, as JSON
    Identity(PlanArgs),
    /// the plan's price by phase, as JSON
    Price(PlanArgs),
    /// the JSON Schema a workflow's inputs compile to
    Schema(SchemaArgs),
    /// the node types FX knows
    Nodes(NodesArgs),
    /// the keys, routes and tools a workflow needs
    Doctor(DoctorArgs),
    /// pin versioned node types and adapters to their source
    Lock(LockArgs),
    /// run a workflow; --live admits paid calls, within a ceiling
    Run(RunArgs),
    /// continue an exact recorded run using its saved execution context
    Resume(ResumeArgs),
    /// start a fresh attempt of an existing run
    Rerun(RerunArgs),
    #[command(name = verbs::viewer_run::CHILD_VERB, hide = true)]
    ViewerRun,
    /// invoke one managed capability without authoring a workflow
    Call(CallArgs),
    #[command(hide = true)]
    CallHost,
    #[cfg(unix)]
    #[command(hide = true)]
    HostOperation {
        #[arg(value_parser = ["status", "deliver"])]
        action: String,
        id: String,
    },
    /// draw the next take of one step of a run
    Reroll(RerollArgs),
    /// use one take of a step of a run from now on
    Pick(PickArgs),
    /// list or repair a takes file
    Takes(TakesArgs),
    /// the cache's long provider jobs; --forget one once you have checked the provider
    Jobs(JobsArgs),
    /// a run's record projected to its state, as JSON
    Project(ProjectArgs),
    /// read bounded recorded events or a consistent snapshot, as JSON; never executes code
    Observe(ObserveArgs),
    /// export a terminal saved run for portable inspection; never executes or uploads
    Export(ExportArgs),
    /// discover recorded files or resolve a portable reference to a private local path
    Files(FilesArgs),
    /// a run's summary, from its own folder
    Inspect(InspectArgs),
    /// answer one recorded waiting step in an exact run
    Respond(RespondArgs),
    /// request cancellation of one exact run invocation, without starting a service
    Cancel(CancelArgs),
    /// let active steps finish and durably pause one exact run invocation
    Pause(CancelArgs),
    /// list the project's runs, or remove runs it no longer needs
    Runs(RunsArgs),
    /// prune the project's cache of what no run still needs
    Cache(CacheArgs),
    /// serve a workflow plan or an existing run on loopback; never starts a run
    #[command(hide = true)]
    View(ViewArgs),
}

/// Initialize the recommended project configuration.
#[derive(Debug, Args, Clone)]
pub struct InitArgs {
    /// project directory (default: here)
    pub directory: Option<String>,
    /// start from this template (see --list-templates); `starter` is the built-in one
    #[arg(long, value_name = "NAME")]
    pub template: Option<String>,
    /// list the templates and exit
    #[arg(long, conflicts_with_all = ["template", "directory"])]
    pub list_templates: bool,
    /// read templates from a checkout, a .tar.gz or its URL instead of the release (testing)
    #[arg(long, hide = true, value_name = "SOURCE", requires = "template")]
    pub template_source: Option<String>,
    /// print the result as JSON
    #[arg(long)]
    pub json: bool,
}

/// Install a named template as its own project.
#[derive(Debug, Args)]
pub struct AddArgs {
    /// indexed template name or GitHub OWNER/REPO@REF
    pub name: String,
    /// new project folder (default: the template or repository name)
    pub destination: Option<String>,
    /// select a GitHub starter workflow by file name without its extension
    #[arg(long, value_name = "NAME")]
    pub workflow: Option<String>,
    /// fetch the GitHub template using your existing GitHub CLI (gh) authentication
    #[arg(long, conflicts_with = "template_source")]
    pub github_auth: bool,
    /// read templates from a checkout, a .tar.gz or its URL instead of the release (testing)
    #[arg(long, hide = true, value_name = "SOURCE")]
    pub template_source: Option<String>,
    /// print the result as JSON
    #[arg(long)]
    pub json: bool,
}

/// Start one local project service.
#[derive(Debug, Args, Clone)]
pub struct StartArgs {
    /// directory in the project (default: here)
    #[arg(long, value_name = "DIRECTORY")]
    pub project: Option<String>,
    /// fixed loopback port; remembered locally (default: 8787); zero is refused
    #[arg(long)]
    pub port: Option<u16>,
    /// detach and return after verified readiness; no login or crash supervision
    #[arg(long)]
    pub background: bool,
    /// open the project dashboard after readiness
    #[arg(long)]
    pub open: bool,
    /// print the verified service status as JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args, Clone)]
pub struct StatusArgs {
    /// directory in the project (default: here)
    #[arg(long, value_name = "DIRECTORY")]
    pub project: Option<String>,
    /// exact local project directory, without ancestor discovery
    #[arg(long, conflicts_with = "project", value_name = "DIRECTORY")]
    pub project_root: Option<String>,
    /// print the verified service status as JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args, Clone)]
pub struct ServiceArgs {
    /// directory in the project (default: here)
    #[arg(long, value_name = "DIRECTORY")]
    pub project: Option<String>,
    /// print the service status as JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args, Clone)]
pub struct LogsArgs {
    /// directory in the project (default: here)
    #[arg(long, value_name = "DIRECTORY")]
    pub project: Option<String>,
    /// number of final lines, from 1 to 10000
    #[arg(long, default_value_t = 100)]
    pub lines: usize,
}

#[derive(Debug, Args, Clone)]
pub struct PlanCommandArgs {
    #[command(flatten)]
    pub plan: PlanArgs,
    /// save the materialized plan to the project catalog and print its viewer route
    #[arg(long, conflicts_with_all = ["open", "standalone", "prepared"])]
    pub register: bool,
}

/// The common options of the planning verbs, plus the verb-specific flags.
#[derive(Debug, Args, Clone, Default)]
pub struct PlanArgs {
    /// require an applicable cost forecast for uncached paid work
    #[arg(long)]
    pub require_estimates: bool,
    /// Internal SDK envelope: graph, price and resolved model facts from one decision.
    #[arg(long, hide = true, requires = "json")]
    pub prepared: bool,
    /// Internal immutable model facts supplied by a prepared SDK plan.
    #[arg(long, hide = true, value_name = "FILE")]
    pub resolved_models: Option<String>,
    /// a workflow file, a workflow id, or a builder file.py:function or file.ts:function
    pub target: String,
    /// inputs YAML; repeatable; later files win
    #[arg(long = "inputs", value_name = "FILE")]
    pub inputs: Vec<String>,
    /// a route table (fx: routes/v1); repeatable; leaves the built-in table out
    #[arg(long = "routes", value_name = "FILE")]
    pub routes: Vec<String>,
    /// an argument for a builder target
    #[arg(long = "arg", value_name = "NAME=VALUE")]
    pub arg: Vec<String>,
    /// the ceiling in US dollars
    #[arg(long = "max-usd", value_name = "USD", allow_negative_numbers = true)]
    pub max_usd: Option<String>,
    /// plan: exit 1 when the plan has problems
    #[arg(long)]
    pub check: bool,
    /// plan: print the graph or registration receipt as JSON
    #[arg(long)]
    pub json: bool,
    /// plan: exit 1 unless every step is cached
    #[arg(long = "expect-cached")]
    pub expect_cached: bool,
    /// plan: open the materialized plan in the default browser
    #[arg(long, conflicts_with = "json")]
    pub open: bool,
    /// plan: serve this plan in a foreground viewer on an available port
    #[arg(long, conflicts_with = "json")]
    pub standalone: bool,
    /// workflow input flags (separated before parsing)
    #[arg(skip)]
    pub rest: Vec<String>,
}

#[derive(Debug, Args, Clone)]
pub struct SchemaArgs {
    pub target: String,
}

#[derive(Debug, Args, Clone)]
pub struct NodesArgs {
    /// a built-in's name or `fx/<name>@<major>`
    #[arg(value_name = "TYPE")]
    pub type_: Option<String>,
}

#[derive(Debug, Args, Clone)]
pub struct DoctorArgs {
    pub target: Option<String>,
}

#[derive(Debug, Args, Clone)]
pub struct LockArgs {
    /// a folder (or a file) in the project to lock (default: here)
    #[arg(value_name = "WHERE")]
    pub r#where: Option<String>,
    #[arg(
        long = "same",
        value_name = "NODE",
        help = "confirm that <path>#<attr> did not change behaviour; repeatable"
    )]
    pub same: Vec<String>,
    /// check fx.lock without writing it
    #[arg(long)]
    pub check: bool,
}

/// `run`: the planning options, plus the run's own.
#[derive(Debug, Args, Clone, Default)]
pub struct RunArgs {
    /// require an applicable cost forecast for uncached paid work
    #[arg(long)]
    pub require_estimates: bool,
    /// Internal immutable model facts supplied by a prepared SDK plan.
    #[arg(long, hide = true, value_name = "FILE")]
    pub resolved_models: Option<String>,
    /// a workflow file, a workflow id, or a builder file.py:function or file.ts:function
    pub target: String,
    /// inputs YAML; repeatable; later files win
    #[arg(long = "inputs", value_name = "FILE")]
    pub inputs: Vec<String>,
    /// a route table (fx: routes/v1); repeatable; leaves the built-in table out
    #[arg(long = "routes", value_name = "FILE")]
    pub routes: Vec<String>,
    /// an argument for a builder target
    #[arg(long = "arg", value_name = "NAME=VALUE")]
    pub arg: Vec<String>,
    /// the ceiling in US dollars for new paid work
    #[arg(long = "max-usd", value_name = "USD", allow_negative_numbers = true)]
    pub max_usd: Option<String>,
    /// admit paid calls; provider keys come from the environment or the project's .env
    #[arg(long)]
    pub live: bool,
    /// stop before a later phase that may take the run past this amount
    #[arg(long = "yes-up-to", value_name = "USD", allow_negative_numbers = true)]
    pub yes_up_to: Option<String>,
    /// stay attached while a workflow waits for external answers or deadlines
    #[arg(long)]
    pub wait_for_answers: bool,
    /// copy an output after the run: OUTPUT=PATH, {key} for each element; repeatable; names are
    /// checked before the run
    #[arg(long = "deliver", value_name = "OUTPUT=PATH")]
    pub deliver: Vec<String>,
    /// the run folder, relative to here (default: a new one under the project's runs folder);
    /// a folder that holds a run of the same plan is resumed
    #[arg(long = "run", value_name = "FOLDER", conflicts_with_all = ["name", "resume"])]
    pub run: Option<String>,
    /// create a named run; an existing name is an error
    #[arg(long, value_name = "NAME", conflicts_with = "resume")]
    pub name: Option<String>,
    /// resume an existing named run with the same planned target and inputs
    #[arg(long, value_name = "NAME")]
    pub resume: Option<String>,
    /// retrieve retained provider results without submitting new provider work
    #[arg(long, requires = "live", conflicts_with_all = ["name", "stand_in"])]
    pub recover: bool,
    /// answer paid calls with a stand-in, offline and for nothing: FILE#FUNCTION (.py, .ts, .mts,
    /// .js or .mjs), or - for a socket on standard input (SDKs); never with --live or --yes-up-to
    #[arg(long = "stand-in", value_name = "SOURCE", allow_hyphen_values = true)]
    pub stand_in: Option<String>,
    /// use an invocation-owned viewer on an available port; no project service needed
    #[arg(long, conflicts_with = "no_view")]
    pub standalone: bool,
    /// suppress viewer registration and hosting for this invocation
    #[arg(long)]
    pub no_view: bool,
    /// open the run's viewer in the default browser after initialization
    #[arg(long, conflicts_with = "no_view")]
    pub open: bool,
    /// workflow input flags (separated before parsing)
    #[arg(skip)]
    pub rest: Vec<String>,
}

/// Continue the same attempt in a new runner invocation.
#[derive(Debug, Args)]
pub struct ResumeArgs {
    /// a run ID, WORKFLOW_ID/NAME, or an exact run folder
    #[arg(value_name = "RUN")]
    pub run: String,
    /// retrieve retained provider results without submitting new provider work
    #[arg(long, requires = "live")]
    pub recover: bool,
    #[command(flatten)]
    pub options: SavedRunOptions,
}

#[derive(Debug, Args)]
pub struct RerunArgs {
    /// a run ID, WORKFLOW_ID/NAME, or an exact run folder
    #[arg(value_name = "RUN")]
    pub run: Option<String>,
    /// use a particular numbered attempt as the source
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u64).range(1..))]
    pub attempt: Option<u64>,
    /// retry a start request with the same key
    #[arg(long, value_name = "KEY", value_parser = verbs::history::request_id)]
    pub request_id: Option<String>,
    #[command(flatten)]
    pub options: SavedRunOptions,
}

#[derive(Debug, Args)]
pub struct SavedRunOptions {
    /// Recover an attached operation without publishing its recorded outputs.
    #[arg(long, requires = "live", hide = true)]
    pub collect_only: bool,
    /// require an applicable cost forecast for uncached paid work
    #[arg(long)]
    pub require_estimates: bool,
    /// admit paid calls again using the current spending authorization
    #[arg(long)]
    pub live: bool,
    /// the ceiling in US dollars for paid work
    #[arg(long, value_name = "USD", allow_negative_numbers = true)]
    pub max_usd: Option<String>,
    /// stop before a later phase that may take the run past this amount
    #[arg(long, value_name = "USD", allow_negative_numbers = true)]
    pub yes_up_to: Option<String>,
    /// stay attached while a workflow waits for external answers or deadlines
    #[arg(long)]
    pub wait_for_answers: bool,
    /// suppress viewer registration and hosting for this invocation
    #[arg(long)]
    pub no_view: bool,
    /// use an invocation-owned viewer on an available port
    #[arg(long, conflicts_with = "no_view")]
    pub standalone: bool,
    /// open the run's viewer in the default browser after initialization
    #[arg(long, conflicts_with = "no_view")]
    pub open: bool,
}

/// Invoke one managed capability using the working directory's project configuration.
#[derive(Debug, Args)]
pub struct CallArgs {
    /// the capability to invoke
    #[arg(value_parser = ["image.generate", "video.generate", "text.generate"])]
    pub capability: String,
    /// the generation prompt, treated as literal text
    #[arg(long, value_name = "TEXT")]
    pub prompt: String,
    /// literal system instructions for text generation
    #[arg(long, value_name = "TEXT")]
    pub system: Option<String>,
    /// override the project's route for this capability
    #[arg(long, value_name = "SELECTOR", value_parser = clap::builder::NonEmptyStringValueParser::new())]
    pub route: Option<String>,
    /// the requested image background
    #[arg(long, value_parser = ["auto", "opaque", "transparent"])]
    pub background: Option<String>,
    /// the requested image size, auto or WxH
    #[arg(long, value_name = "SIZE")]
    pub size: Option<String>,
    /// the image format requested from the provider (defaults to PNG)
    #[arg(long, value_parser = ["png", "svg", "gif"])]
    pub output_format: Option<String>,
    /// locally encode a generated PNG as lossless WebP, or set --export-quality
    #[arg(long, value_parser = ["webp"])]
    pub export_format: Option<String>,
    /// use lossy WebP color at this quality, preserving alpha
    #[arg(long, requires = "export_format", value_name = "0..100", value_parser = clap::value_parser!(u8).range(0..=100))]
    pub export_quality: Option<u8>,
    /// the requested video duration in seconds
    #[arg(long, value_name = "SECONDS", allow_negative_numbers = true)]
    pub duration: Option<f64>,
    /// the requested video resolution
    #[arg(long, value_name = "RESOLUTION")]
    pub resolution: Option<String>,
    /// the requested video aspect ratio
    #[arg(long, value_name = "RATIO")]
    pub aspect_ratio: Option<String>,
    /// admit a live provider call, including routes that use a subscription
    #[arg(long)]
    pub live: bool,
    /// the ceiling in US dollars; overrides budget.max_usd in fx.yaml
    #[arg(long, value_name = "USD", allow_negative_numbers = true)]
    pub max_usd: Option<String>,
    /// answer the call offline with a file's function
    #[arg(long, value_name = "FILE#FUNCTION", conflicts_with = "live")]
    pub stand_in: Option<String>,
    /// also write the generated file to this new path
    #[arg(long, value_name = "FILE")]
    pub out: Option<std::path::PathBuf>,
    /// validate the request and report the resolved route and forecast
    #[arg(long, conflicts_with_all = ["live", "stand_in", "fresh", "out"])]
    pub dry_run: bool,
    /// request a fresh result, with --live or --stand-in
    #[arg(long)]
    pub fresh: bool,
    /// print one versioned JSON result
    #[arg(long)]
    pub json: bool,
}

/// `reroll`: the run's takes file gives the step the take after the latest its run drew.
#[derive(Debug, Args, Clone)]
pub struct RerollArgs {
    /// a run folder
    pub run: String,
    /// a step path as the run shows it (`entity['ada'].draw`)
    pub step: String,
    /// accepted and ignored: the advice printed after says `--live` when the run was live
    #[arg(long, hide = true)]
    pub live: bool,
}

/// `pick`: the run's takes file gives the step this take, with its result's digest.
#[derive(Debug, Args, Clone)]
pub struct PickArgs {
    /// a run folder
    pub run: String,
    /// a step path as the run shows it
    pub step: String,
    /// the take to use from now on (1 to 1000)
    #[arg(allow_negative_numbers = true)]
    pub take: String,
}

#[derive(Debug, Args, Clone)]
pub struct TakesArgs {
    #[command(subcommand)]
    pub verb: TakesVerb,
}

#[derive(Debug, Subcommand, Clone)]
pub enum TakesVerb {
    /// the takes file's entries, by step path
    List {
        /// a workflow file or id
        target: String,
    },
    /// move an entry to another step path (refused onto an existing entry)
    Mv {
        /// a workflow file or id
        target: String,
        old: String,
        new: String,
    },
}

#[derive(Debug, Args, Clone)]
pub struct RunsArgs {
    #[command(subcommand)]
    pub verb: RunsVerb,
}

#[derive(Debug, Subcommand, Clone)]
pub enum RunsVerb {
    /// the project's runs, newest first; reads only
    List(RunsListArgs),
    /// remove runs: shows what it would remove, and removes it with --yes
    Remove(RunsRemoveArgs),
}

#[derive(Debug, Args, Clone)]
pub struct RunsListArgs {
    /// only the runs of this workflow id
    #[arg(long, value_name = "ID")]
    pub workflow: Option<String>,
    /// print the runs as JSON
    #[arg(long)]
    pub json: bool,
}

/// The states `runs remove --state` matches (spec/store.md §9).
pub const RUN_STATES: [&str; 12] = [
    "planned",
    "unfinished",
    "pausing",
    "paused",
    "awaiting",
    "succeeded",
    "failed",
    "incomplete",
    "cancelled",
    "empty",
    "removing",
    "missing",
];

#[derive(Debug, Args, Clone)]
pub struct RunsRemoveArgs {
    /// run folders, or WORKFLOW_ID/NAME for a named run
    #[arg(value_name = "RUN", conflicts_with_all = ["workflow", "state", "before"])]
    pub runs: Vec<String>,
    /// the dated runs of this workflow id
    #[arg(long, value_name = "ID")]
    pub workflow: Option<String>,
    /// the dated runs in this state (repeatable)
    #[arg(long, value_name = "STATE", value_parser = RUN_STATES)]
    pub state: Vec<String>,
    /// the dated runs created before this local date
    #[arg(long, value_name = "YYYY-MM-DD")]
    pub before: Option<String>,
    /// remove them; without it nothing is removed
    #[arg(long)]
    pub yes: bool,
    /// print the result as JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args, Clone)]
pub struct CacheArgs {
    #[command(subcommand)]
    pub verb: CacheVerb,
}

#[derive(Debug, Subcommand, Clone)]
pub enum CacheVerb {
    /// remove what no run of the project names: shows what it would remove, and removes it with
    /// --yes
    Prune(CachePruneArgs),
}

#[derive(Debug, Args, Clone)]
pub struct CachePruneArgs {
    /// a user of the cache (as a refusal names it) that no longer uses it (repeatable)
    #[arg(long = "forget-user", value_name = "ID")]
    pub forget_user: Vec<String>,
    /// prune; without it nothing is removed
    #[arg(long)]
    pub yes: bool,
    /// print the result as JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args, Clone)]
pub struct JobsArgs {
    /// forget one job (its call key, 64 hex) once you have checked the provider
    #[arg(long = "forget", value_name = "KEY")]
    pub forget: Option<String>,
}

#[derive(Debug, Args, Clone)]
pub struct ObserveArgs {
    /// a run folder
    pub run: String,
    /// continue strictly after this opaque cursor
    #[arg(long, conflicts_with = "snapshot")]
    pub after: Option<String>,
    /// maximum returned events, 1–1024 (default: 256)
    #[arg(long, default_value_t = 256, conflicts_with = "snapshot")]
    pub limit: usize,
    /// return the plan and complete recorded prefix with its attachment cursor
    #[arg(long)]
    pub snapshot: bool,
}

#[derive(Debug, Args, Clone)]
pub struct ExportArgs {
    /// one exact saved run folder
    pub run: String,
    /// new export directory (its parent must exist)
    #[arg(long, value_name = "DIRECTORY")]
    pub out: String,
    /// include recorded inputs, parameters, schemas and textual output values
    #[arg(long)]
    pub include_values: bool,
    /// include recorded error and diagnostic strings
    #[arg(long)]
    pub include_diagnostics: bool,
    /// print the structured result or refusal as JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args, Clone)]
pub struct FilesArgs {
    #[command(subcommand)]
    pub verb: FilesVerb,
}

#[derive(Debug, Subcommand, Clone)]
pub enum FilesVerb {
    /// list known artifact and source targets without executing user code
    List(FilesListArgs),
    /// resolve one captured file reference without opening the file
    Resolve(FilesResolveArgs),
}

#[derive(Debug, Args, Clone)]
pub struct FilesListArgs {
    /// an existing run folder or saved plan JSON file
    pub target: String,
    /// limit targets to this recorded instance and its workflow sources
    #[arg(long, value_name = "ID")]
    pub instance: Option<String>,
    /// explicit local project binding (never inferred from the current directory)
    #[arg(long, value_name = "DIRECTORY")]
    pub project: Option<String>,
    /// print the structured result or refusal as JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args, Clone)]
pub struct FilesResolveArgs {
    /// a run folder or saved plan JSON file; omit for a catalog reference
    #[arg(required_unless_present_any = ["project", "service_entry"])]
    pub target: Option<String>,
    /// compatibility spelling for catalog lookup
    #[arg(long, conflicts_with = "target", requires = "project", hide = true)]
    pub service_entry: bool,
    /// captured {subject,target} JSON reference
    #[arg(long, value_name = "JSON")]
    pub reference: String,
    /// local project binding and default source root; required without TARGET
    #[arg(long, value_name = "DIRECTORY")]
    pub project: Option<String>,
    /// owning workflow source root when different from the project binding
    #[arg(long, value_name = "DIRECTORY")]
    pub source_root: Option<String>,
    /// print the structured result or refusal as JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args, Clone)]
pub struct ProjectArgs {
    /// a run folder
    pub run: String,
}

#[derive(Debug, Args, Clone)]
pub struct InspectArgs {
    /// a run ID, a run name, a run folder, or a workflow ID (its newest run)
    pub run: String,
    /// inspect a particular numbered attempt
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u64).range(1..))]
    pub attempt: Option<u64>,
    /// list the recorded attempts of this run
    #[arg(long, conflicts_with_all = ["attempt", "verify", "control", "requests", "register", "open", "standalone"])]
    pub history: bool,
    /// re-check every placed file against its record
    #[arg(long)]
    pub verify: bool,
    /// print the summary or registration receipt as JSON
    #[arg(long)]
    pub json: bool,
    /// observe verified local control for an exact run folder or WORKFLOW_ID/NAME
    #[arg(long, conflicts_with_all = ["open", "standalone", "verify"])]
    pub control: bool,
    /// list external answer requests for an exact run folder or WORKFLOW_ID/NAME
    #[arg(long, conflicts_with_all = ["control", "open", "standalone", "verify"])]
    pub requests: bool,
    /// include the viewer URL for an already registered run when the service is running
    #[arg(long, requires = "requests", conflicts_with = "register")]
    pub viewer_url: bool,
    /// register the recorded run in the project catalog and print its viewer route
    #[arg(long, conflicts_with_all = ["open", "standalone", "control"])]
    pub register: bool,
    /// open the recorded run in the default browser
    #[arg(long, conflicts_with = "json")]
    pub open: bool,
    /// serve this recorded run in a foreground viewer on an available port
    #[arg(long, conflicts_with = "json")]
    pub standalone: bool,
}

#[derive(Debug, Args, Clone)]
pub struct RespondArgs {
    /// a run ID, WORKFLOW_ID/NAME, or an exact run folder
    pub run: String,
    /// the request ID reported by inspect --requests
    pub request: String,
    /// the answer as JSON, or - to read JSON from standard input
    #[arg(long, value_name = "ANSWER", allow_hyphen_values = true)]
    pub json: String,
    /// Ingress channel for SDK command wrappers.
    #[arg(long, hide = true, value_parser = ["cli", "sdk"], default_value = "cli")]
    pub source: String,
}

#[derive(Debug, Args, Clone)]
pub struct CancelArgs {
    /// a run ID, WORKFLOW_ID/NAME, or an exact run folder
    pub run: String,
    /// require the current invocation to match this ID
    #[arg(long, value_name = "ID")]
    pub invocation: Option<String>,
    /// wait for this invocation's terminal result and verified local cleanup
    #[arg(long)]
    pub wait: bool,
    /// total wait deadline: a positive integer followed by s, m or h (default: 30s)
    #[arg(long, requires = "wait", value_parser = verbs::control::parse_timeout)]
    pub timeout: Option<std::time::Duration>,
    /// print one structured operational result, including errors
    #[arg(long)]
    pub json: bool,
    /// internal SDK intent label; never a provider or author-code selector
    #[arg(long, hide = true, default_value = "cli", value_parser = ["cli", "sdk"])]
    pub source: String,
}

#[derive(Debug, Args, Clone)]
#[command(group(clap::ArgGroup::new("source").required(true).multiple(false).args(["target", "run", "plan"])))]
pub struct ViewArgs {
    /// a workflow file, a workflow id, or a builder file.py:function or file.ts:function
    pub target: Option<String>,
    /// an existing run folder
    #[arg(long, value_name = "DIRECTORY")]
    pub run: Option<String>,
    /// an already-materialized fx-graph-v1 JSON plan; no author code is loaded
    #[arg(long, value_name = "FILE")]
    pub plan: Option<String>,
    /// inputs YAML for a workflow target; repeatable; later files win
    #[arg(long = "inputs", value_name = "FILE", requires = "target")]
    pub inputs: Vec<String>,
    /// a route table for a workflow target; repeatable
    #[arg(long = "routes", value_name = "FILE", requires = "target")]
    pub routes: Vec<String>,
    /// an argument for a builder target
    #[arg(long = "arg", value_name = "NAME=VALUE", requires = "target")]
    pub arg: Vec<String>,
    /// the planning ceiling in US dollars; viewing never admits paid calls
    #[arg(
        long = "max-usd",
        value_name = "USD",
        allow_negative_numbers = true,
        requires = "target"
    )]
    pub max_usd: Option<String>,
    /// loopback port; 0 asks the operating system for an available port
    #[arg(long, default_value_t = 0)]
    pub port: u16,
    /// open the viewer in the default browser after the server is ready
    #[arg(long, conflicts_with = "no_open")]
    pub open: bool,
    /// compatibility flag: serving without browser launch is already the default
    #[arg(long, hide = true)]
    pub no_open: bool,
    /// workflow input flags, separated before parsing
    #[arg(skip)]
    pub rest: Vec<String>,
}

/// Parses `argv` (the program name first), runs the verb, and maps the outcome to an exit code.
pub fn main(argv: Vec<OsString>) -> ExitCode {
    #[cfg(unix)]
    let attachment = crate::attached::startup_locator();
    let invoker = match Invoker::from_value(std::env::var_os(invoker::VARIABLE)) {
        Ok(invoker) => invoker,
        Err(message) => {
            print_error(&Error::usage(message));
            return ExitCode::from(2);
        }
    };
    invoker::set(invoker);
    let (for_clap, rest) = split_plan_args(&argv);
    let cli = match parse(for_clap, invoker) {
        Ok(cli) => cli,
        Err(error) => {
            // Help and version print to stdout and exit 0; usage errors print to stderr, exit 2.
            let _ = error.print();
            return ExitCode::from(u8::try_from(error.exit_code()).unwrap_or(2));
        }
    };
    #[cfg(unix)]
    let attachment = attachment.and_then(|(locator, token)| {
        if local_discovery(&cli.verb) {
            crate::attached::close_caller_descriptor(&locator);
            None
        } else {
            Some((locator, token))
        }
    });
    crate::interrupt::install();
    if matches!(
        cli.verb,
        Verb::Run(_)
            | Verb::Resume(_)
            | Verb::Rerun(_)
            | Verb::ViewerRun
            | Verb::Call(CallArgs { dry_run: false, .. })
            | Verb::CallHost
    ) {
        crate::interrupt::expect_runner();
    }
    let ran = on_big_stack(move || {
        #[cfg(unix)]
        if let Some((locator, token)) = attachment {
            crate::attached::attach(locator, token)?;
        }
        dispatch(cli.verb, rest)
    });
    // A host the verb did not end (none should be left) goes with what it started, and what the
    // hosts wrote reaches stderr first.
    grida_fx_runtime::host::end_every_host();
    let code = match ran {
        Ok(status) => ExitCode::from(status),
        Err(error) => {
            print_error(&error);
            ExitCode::from(2)
        }
    };
    // A forced end under way (a second Ctrl-C) exits the process itself, with its message.
    let _ending = crate::interrupt::ending();
    code
}

/// Parses `argv` (the program name first) as `invoker`'s command: usage and help name the
/// command the way that launcher's user types it (crate::invoker).
fn parse(argv: Vec<OsString>, invoker: Invoker) -> Result<Cli, clap::Error> {
    let mut command = Cli::command().bin_name(invoker.command());
    let matches = command.try_get_matches_from_mut(argv)?;
    Cli::from_arg_matches(&matches).map_err(|error| error.format(&mut command))
}

#[cfg(unix)]
pub(crate) fn caller_discovery(argv: &[OsString]) -> bool {
    let Ok(invoker) = Invoker::from_value(std::env::var_os(invoker::VARIABLE)) else {
        return false;
    };
    let (args, _) = split_plan_args(argv);
    match parse(args, invoker) {
        Ok(cli) => local_discovery(&cli.verb),
        Err(error) => matches!(
            error.kind(),
            clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion
        ),
    }
}

#[cfg(unix)]
fn local_discovery(verb: &Verb) -> bool {
    matches!(
        verb,
        Verb::Schema(_)
            | Verb::Init(InitArgs {
                list_templates: true,
                ..
            })
    )
}

/// The stack a verb runs on. Reserved, not committed: pages are touched only as deep as the
/// recursion goes.
pub const VERB_STACK: usize = 256 * 1024 * 1024;

/// Runs `work` on a thread with a [`VERB_STACK`] stack and returns what it returns. A panic in
/// `work` is resumed on the calling thread (its message was printed where it happened). When the
/// platform cannot make such a thread, `work` runs here.
pub fn on_big_stack<T, F>(work: F) -> T
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    // The closure moves into the thread only when the thread is made; keep it to run here
    // otherwise.
    let slot = std::sync::Arc::new(std::sync::Mutex::new(Some(work)));
    let shared = std::sync::Arc::clone(&slot);
    let spawned = std::thread::Builder::new()
        .name("grida-fx".into())
        .stack_size(VERB_STACK)
        .spawn(move || {
            let work = shared
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
            work.map(|work| work())
        });
    match spawned.map(std::thread::JoinHandle::join) {
        Ok(Ok(Some(value))) => value,
        Ok(Err(panic)) => std::panic::resume_unwind(panic),
        Ok(Ok(None)) | Err(_) => {
            let work = slot
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
                .expect("the verb ran neither there nor here");
            work()
        }
    }
}

/// Runs one verb: `Ok(exit status)`, or an error (exit 2). `rest` holds a planning verb's
/// workflow input flags.
fn dispatch(verb: Verb, rest: Vec<String>) -> Result<u8, Error> {
    let planning = |which: PlanVerb, mut args: PlanArgs, rest: Vec<String>| {
        args.rest = rest;
        verbs::planning::run(which, &args)
    };
    match verb {
        Verb::Init(args) => verbs::init::init(&args),
        Verb::Add(args) => verbs::init::add(&args),
        Verb::Start(args) => verbs::service::start(&args),
        Verb::Status(args) => verbs::service::status(&args),
        Verb::Stop(args) => verbs::service::stop(&args),
        Verb::Logs(args) => verbs::service::logs(&args),
        Verb::Plan(args) => planning(
            PlanVerb::Plan {
                register: args.register,
            },
            args.plan,
            rest,
        ),
        Verb::Expand(args) => planning(PlanVerb::Expand, args, rest),
        Verb::Identity(args) => planning(PlanVerb::Identity, args, rest),
        Verb::Price(args) => planning(PlanVerb::Price, args, rest),
        Verb::Schema(args) => verbs::schema::run(&args),
        Verb::Nodes(args) => verbs::nodes::run(&args),
        Verb::Doctor(args) => verbs::doctor::run(&args),
        Verb::Lock(args) => verbs::lock::run(&args),
        Verb::Run(mut args) => {
            args.rest = rest;
            verbs::run::run(&args)
        }
        Verb::Resume(args) => verbs::resume::run(&args),
        Verb::Rerun(args) => verbs::resume::rerun(&args),
        Verb::ViewerRun => verbs::viewer_run::child(),
        Verb::Call(args) => verbs::call::run(&args),
        Verb::CallHost => verbs::call::host::run(),
        #[cfg(unix)]
        Verb::HostOperation { action, id } => crate::attached::operation(&action, &id),
        Verb::Reroll(args) => verbs::takes::reroll(&args),
        Verb::Pick(args) => verbs::takes::pick(&args),
        Verb::Takes(args) => verbs::takes::takes(&args),
        Verb::Jobs(args) => verbs::jobs::run(&args),
        Verb::Project(args) => verbs::project::run(&args),
        Verb::Observe(args) => verbs::observe::run(&args),
        Verb::Export(args) => verbs::export::run(&args),
        Verb::Files(args) => verbs::files::run(&args),
        Verb::Inspect(args) => verbs::inspect::run(&args),
        Verb::Respond(args) => verbs::waiting::respond(&args),
        Verb::Cancel(args) => verbs::control::cancel(&args),
        Verb::Pause(args) => verbs::control::pause(&args),
        Verb::Runs(args) => verbs::runs::run(&args),
        Verb::Cache(args) => verbs::cache::run(&args),
        Verb::View(mut args) => {
            args.rest = rest;
            verbs::view::run(&args)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Recurses `depth` times with a 1 KiB frame that the optimizer cannot drop.
    fn deep(depth: usize) -> usize {
        let frame = std::hint::black_box([depth as u8; 1024]);
        if depth == 0 {
            return usize::from(frame[0]);
        }
        deep(depth - 1) + usize::from(std::hint::black_box(frame)[1023] == 0)
    }

    #[test]
    fn a_verb_runs_deeper_than_a_thread_stack() {
        // At least 16 MiB of frames: past a test thread's 2 MiB and the main thread's 8 MiB.
        let depth = 16 * 1024;
        assert!(on_big_stack(move || deep(depth)) > 0);
    }

    #[test]
    fn a_verb_returns_its_value() {
        assert_eq!(on_big_stack(|| Ok::<u8, Error>(1)).unwrap(), 1);
        let error = on_big_stack(|| Err::<u8, Error>(Error::usage("no"))).unwrap_err();
        assert_eq!(error.message, "no");
    }

    #[test]
    fn a_panic_in_a_verb_stays_a_panic() {
        let caught = std::panic::catch_unwind(|| on_big_stack(|| -> u8 { panic!("broken") }));
        let payload = caught.unwrap_err();
        assert_eq!(payload.downcast_ref::<&str>(), Some(&"broken"));
    }

    #[test]
    fn repeated_options_take_the_last_value_and_lists_keep_every_one() {
        let parse = |args: &[&str]| {
            let argv = std::iter::once("grida-fx").chain(args.iter().copied());
            Cli::try_parse_from(argv).unwrap()
        };
        let Verb::Plan(plan) = parse(&[
            "plan",
            "case",
            "--max-usd",
            "1",
            "--max-usd",
            "-2",
            "--check",
            "--check",
            "--inputs",
            "a.yaml",
            "--inputs",
            "b.yaml",
        ])
        .verb
        else {
            panic!("not plan")
        };
        let plan = plan.plan;
        assert_eq!(plan.max_usd.as_deref(), Some("-2"));
        assert!(plan.check);
        assert_eq!(plan.inputs, ["a.yaml", "b.yaml"]);
        let Verb::Lock(lock) = parse(&["lock", "proj", "--same", "a", "--same", "b"]).verb else {
            panic!("not lock")
        };
        assert_eq!(lock.r#where.as_deref(), Some("proj"));
        assert_eq!(lock.same, ["a", "b"]);
    }

    #[test]
    fn control_flags_require_exact_usage_without_planning_argument_split() {
        let parse = |args: &[&str]| {
            Cli::try_parse_from(std::iter::once("grida-fx").chain(args.iter().copied()))
        };
        assert!(parse(&["cancel", "case/baseline", "--timeout", "1s"]).is_err());
        assert!(parse(&["cancel", "case/baseline", "--wait", "--timeout", "0s"]).is_err());
        assert!(parse(&["inspect", "case/baseline", "--control", "--standalone"]).is_err());
        assert!(parse(&["inspect", "case/baseline", "--control", "--open"]).is_err());
        let Verb::Cancel(args) = parse(&[
            "cancel",
            "case/baseline",
            "--invocation",
            "0123456789abcdef",
            "--wait",
            "--timeout",
            "2m",
            "--json",
        ])
        .unwrap()
        .verb
        else {
            panic!("not cancel");
        };
        assert_eq!(args.invocation.as_deref(), Some("0123456789abcdef"));
        assert_eq!(args.timeout, Some(std::time::Duration::from_secs(120)));
        assert!(args.wait && args.json);
        let Verb::Inspect(args) = parse(&["inspect", "case/baseline", "--control", "--json"])
            .unwrap()
            .verb
        else {
            panic!("not inspect");
        };
        assert!(args.control && args.json);
    }
}
