//! Setting up a plan: targets, workflow lookup, builders, inputs, routes, takes, the registry.
//!
//! `make_planner` does, in this order (the order decides which error a broken setup shows):
//! 0. a builder target given workflow input flags is refused at once
//!    (`unknown flag <x>; a builder takes its arguments as --arg`), before any builder runs;
//! 1. the planning project: [`Project::find`] from the workflow file for a `.yaml`/`.yml` target,
//!    else from `cwd`;
//! 2. the workflow: a builder (`<file>:<function>`: a file ending `.py`, `.ts`, `.mts`, `.js`
//!    or `.mjs`, and an identifier; a `.tsx`, `.cts`, `.cjs` or declaration file is refused
//!    first, `<file>:<function>: no node host for .<suffix> modules`), run through the `build` of
//!    the host of its language ([`crate::host::Language::of_module`]) after
//!    [`NodeHost::open_project`] on the planning project, cwd = the working directory;
//!    `load_failed` → `no builder file …` / `… has no function …`, `build_failed` → its message;
//!    exit 2), else [`find_workflow`] (by id: the planning project's root files, then the folders
//!    of its `workflows` setting, which may lie outside it) and
//!    [`crate::docs::workflow::load_workflow`]. Builder documents are validated like files; their
//!    plan-digest source is `<path>:<function>` and their home is the planning project;
//! 3. the inputs schema ([`crate::inputs::compile_inputs`], `$ref` relative to the home);
//! 4. input flags from `rest`, then the inputs ([`crate::inputs::bind::load_inputs`]; `--inputs`
//!    files relative to `cwd`, named as typed);
//! 5. the planning project's own adapters ([`crate::adapters::load_declared`]: `adapter.load`
//!    on the planning host, pointed at the planning project, each held to that project's fx.lock
//!    `adapters`; one that cannot be loaded is `fx.yaml: providers.<name>.adapter: <sentence>`);
//!    then the home project (the nearest fx.yaml at or above the workflow file, also for a
//!    workflow found outside the planning project), its fx.lock, the registry (route defaults:
//!    the home's, overridden by the planning project's), and [`NodeHost::open_project`] on the
//!    home;
//! 6. the route catalog ([`crate::routes::load_catalog`]: the request's built-in table unless
//!    `--routes` is given, the planning project's `route_tables`, then `--routes` files relative
//!    to `cwd`);
//! 7. the takes file ([`crate::docs::takes`]): next to the workflow file, or in the folder of the
//!    builder's `takes_anchor`; in the planning project's root when the home differs.
//!
//! Every error is fatal (exit 2). Planning writes nothing.

use crate::docs::lock::LockFile;
use crate::docs::project::Project;
use crate::docs::takes::Takes;
use crate::docs::workflow::{LoadedWorkflow, parse_workflow};
use crate::error::{Error, Result};
use crate::expand::NodeResult;
use crate::host::{HostFailure, NodeHost};
use crate::inputs::bind::RootInputs;
use crate::money::Usd;
use crate::registry::{Registry, relative_inside, resolve_path};
use crate::routes::RouteTable;
use grida_fx_protocol::BuildParams;
use indexmap::IndexMap;
use regex::Regex;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::LazyLock;

/// The project file's name, never a workflow.
const PROJECT_FILE: &str = "fx.yaml";

/// Portable source label of the engine's workflow for an inline `image.generate` call.
pub const INLINE_IMAGE_SOURCE: &str = "fx:call/image.generate";

/// Portable source label of the engine's workflow for an inline `video.generate` call.
pub const INLINE_VIDEO_SOURCE: &str = "fx:call/video.generate";

/// Portable source label of the engine's workflow for an inline `text.generate` call.
pub const INLINE_TEXT_SOURCE: &str = "fx:call/text.generate";

/// Whether a workflow source is reserved for an engine-owned one-shot call.
pub fn is_inline_call_source(source: &str) -> bool {
    matches!(
        source,
        INLINE_IMAGE_SOURCE | INLINE_VIDEO_SOURCE | INLINE_TEXT_SOURCE
    )
}

/// `file.py:function` or `file.ts:function` (also `.mts`, `.js`, `.mjs`); `.tsx`, `.cts` and
/// `.cjs` are builder targets too, refused when loaded (module doc, step 2).
static BUILDER_TARGET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?P<file>.+\.(?:py|ts|mts|js|mjs|tsx|cts|cjs)):(?P<name>[A-Za-z_][A-Za-z0-9_]*)$")
        .expect("a valid pattern")
});

/// A target as written on the command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A workflow file (`*.yaml`, `*.yml`, `*.json`) or a workflow id.
    Workflow(String),
    /// `file.py:function`, `file.ts:function` (module doc, step 2).
    Builder { file: String, function: String },
}

impl Target {
    /// Classifies a target: a builder only when the function part is an identifier and the file
    /// ends in a module suffix (`.py`, `.ts`, `.mts`, `.js`, `.mjs`, or the refused `.tsx`,
    /// `.cts`, `.cjs`); anything else is a workflow file or id (`b.py:bad-name` is looked up as
    /// an id).
    pub fn parse(text: &str) -> Target {
        match BUILDER_TARGET.captures(text) {
            Some(captures) => Target::Builder {
                file: captures["file"].to_string(),
                function: captures["name"].to_string(),
            },
            None => Target::Workflow(text.to_string()),
        }
    }
}

/// Whether a target names a workflow file by its suffix (`.yaml`, `.yml`, `.json`, case
/// sensitive).
pub fn is_workflow_file(target: &str) -> bool {
    matches!(
        Path::new(target).extension().and_then(|s| s.to_str()),
        Some("yaml" | "yml" | "json")
    )
}

/// `path` joined to `cwd` unless absolute.
fn absolute(cwd: &Path, path: &str) -> PathBuf {
    cwd.join(path)
}

/// Finds a workflow: a path with a `.yaml`/`.yml`/`.json` suffix, relative to `cwd`
/// (`no workflow file {target}`); else a workflow whose `id` is `target` among
/// [`project_workflow_files`] (`workflow id {repr} is declared twice: {labels}`;
/// `no workflow with id {repr} under {project folder name}`). Files that are not UTF-8, do not
/// mention `workflow/v1`, or do not parse are skipped while searching. When no file declares the
/// id, a skipped file that does not parse but whose text mentions both `workflow/v1` and the id
/// is reported instead, with the strict loader's error (the first such file in search order), so
/// a workflow that is refused is not called missing. A path found by id is returned as found:
/// its `workflows` folder joined to the project root, so it may lie outside the project; a file
/// target with its symbolic links resolved. Messages name a found file as `search_label` does.
pub fn find_workflow(target: &str, project: &Project, cwd: &Path) -> Result<PathBuf> {
    if is_workflow_file(target) {
        let path = absolute(cwd, target);
        let path = crate::project_access::path(&path)
            .map_err(|_| Error::plan(format!("no workflow file {target}")))?;
        if !path.is_file() {
            return Err(Error::plan(format!("no workflow file {target}")));
        }
        return Ok(resolve_path(&path));
    }
    let mut matches = Vec::new();
    let mut refused: Option<Error> = None;
    for path in project_workflow_files(project) {
        let Ok(bytes) = crate::project_access::path(&path).and_then(std::fs::read) else {
            continue;
        };
        let Ok(text) = std::str::from_utf8(&bytes) else {
            continue;
        };
        if !text.contains("workflow/v1") {
            continue;
        }
        let label = search_label(project, &path);
        let document = match crate::yaml::load(&bytes, &label) {
            Ok(document) => document,
            Err(error) => {
                if refused.is_none() && text.contains(target) {
                    refused = Some(error.into());
                }
                continue;
            }
        };
        let declares = document.get("fx").and_then(Value::as_str) == Some("workflow/v1")
            && document.get("id").and_then(Value::as_str) == Some(target);
        if declares {
            matches.push(path);
        }
    }
    if matches.is_empty()
        && let Some(error) = refused
    {
        return Err(error);
    }
    let repr = crate::text::py_repr_str(target);
    match matches.len() {
        0 => Err(Error::plan(format!(
            "no workflow with id {repr} under {}",
            project
                .root
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        ))),
        1 => Ok(matches.remove(0)),
        _ => {
            let names: Vec<String> = matches
                .iter()
                .map(|path| search_label(project, path))
                .collect();
            Err(Error::plan(format!(
                "workflow id {repr} is declared twice: {}",
                names.join(", ")
            )))
        }
    }
}

/// A search file as messages name it: its path relative to the project root, lexically (so a
/// folder listed as `../shared` keeps its `..`); else, under a folder listed by an absolute path
/// outside the project, that entry as written and the path below it; else its file name.
fn search_label(project: &Project, path: &Path) -> String {
    let posix = |rest: &Path| {
        rest.components()
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/")
    };
    if let Ok(rest) = path.strip_prefix(&project.root) {
        return posix(rest);
    }
    for entry in &project.document.workflows {
        if let Ok(rest) = path.strip_prefix(project.root.join(entry)) {
            return format!("{}/{}", entry.trim_end_matches('/'), posix(rest));
        }
    }
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The files searched for a workflow id (spec/store.md, *Finding a workflow by id*): the root's
/// own `*.yaml`/`*.yml` entries sorted; then, for each folder of the project's `workflows`
/// setting in its listed order (joined to the root, so it may be absolute or lie outside the
/// project), that folder and every folder below it (symbolic links to folders not followed) in
/// the sorted order of their paths, each folder's entries sorted. Never `fx.yaml`, never a name
/// containing `.takes.`, regular files only. Suffixes are case sensitive; `.json` files are never
/// found by id. A listed folder that does not exist adds nothing. A file reached again through
/// folders that overlap (`[library, library/thing]`) is kept only where it was first found;
/// files are compared by their folder, with its symbolic links resolved, and their name.
pub fn project_workflow_files(project: &Project) -> Vec<PathBuf> {
    let mut found = Vec::new();
    candidates(&project.root, &mut found);
    for entry in &project.document.workflows {
        let listed = project.root.join(entry);
        if !listed.is_dir() {
            continue;
        }
        let mut folders = Vec::new();
        walk_folders(&listed, &mut folders);
        folders.sort_by(|a, b| a.to_string_lossy().cmp(&b.to_string_lossy()));
        for folder in folders {
            candidates(&folder, &mut found);
        }
    }
    let mut seen = HashSet::new();
    found.retain(|path| {
        let folder = path.parent().unwrap_or(path);
        let name = path.file_name().unwrap_or_default();
        seen.insert(crate::inputs::bind::resolve(folder).join(name))
    });
    found
}

/// The workflow-file candidates directly in `folder`, sorted by name.
fn candidates(folder: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = crate::project_access::path(folder).and_then(std::fs::read_dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let suffix = Path::new(name).extension().and_then(|s| s.to_str());
        let named = name != PROJECT_FILE && !name.contains(".takes.");
        if matches!(suffix, Some("yaml" | "yml")) && named && path.is_file() {
            found.push(path);
        }
    }
}

/// `folder` and every folder below it, without following symbolic links.
fn walk_folders(folder: &Path, folders: &mut Vec<PathBuf>) {
    folders.push(folder.to_path_buf());
    let Ok(entries) = crate::project_access::path(folder).and_then(std::fs::read_dir) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            walk_folders(&entry.path(), folders);
        }
    }
}

/// What a planning verb asked for.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlanRequest {
    pub target: String,
    /// The working directory, absolute.
    pub cwd: PathBuf,
    /// `--inputs` files as typed (relative to `cwd` unless absolute).
    pub input_files: Vec<String>,
    /// The arguments the verb did not take: workflow input flags.
    pub rest: Vec<String>,
    /// `--arg NAME=VALUE` pairs, already split; a repeated name keeps the last.
    pub arguments: IndexMap<String, String>,
    /// `--routes` files as typed.
    pub routes: Vec<String>,
    /// `--max-usd`.
    pub max_usd: Option<Usd>,
    /// The built-in default route table (identity.md §7), left out when `routes` is not empty.
    /// The `grida-fx` command passes its adapters' table; the default is empty.
    pub builtin_routes: RouteTable,
}

/// Everything a plan is made from. Owned, so expansion can run again (at-plan rounds; the
/// runner after each result) against the same registry.
#[derive(Debug)]
pub struct Planner {
    pub cwd: PathBuf,
    /// The project planning happens in (runs, cache, budget, route overrides).
    pub project: Project,
    /// The workflow's own project (`./` paths, node modules, fx.lock, sources).
    pub home: Project,
    pub workflow: Rc<LoadedWorkflow>,
    /// The compiled inputs schema.
    pub input_schema: Value,
    pub inputs: RootInputs,
    pub routes: RouteTable,
    pub takes: Takes,
    pub takes_path: PathBuf,
    pub registry: Registry,
    /// Results known while planning (at-plan results, and the runner's results).
    pub results: IndexMap<String, NodeResult>,
    pub max_usd: Option<Usd>,
    /// A fresh inline invocation's identity discriminator. Ordinary plans leave it unset.
    pub fresh_id: Option<String>,
}

impl Planner {
    /// Whether the workflow was built by the engine for an inline call.
    pub fn is_inline_call(&self) -> bool {
        is_inline_call_source(&self.workflow.source)
    }
}

/// A workflow as loaded by steps 1 and 2 of [`make_planner`].
struct LoadedTarget {
    /// The planning project.
    project: Project,
    workflow: LoadedWorkflow,
    /// For a builder: the folder its takes file lives in.
    builder_takes: Option<PathBuf>,
}

impl LoadedTarget {
    fn is_builder(&self) -> bool {
        self.builder_takes.is_some()
    }

    /// The workflow's home project: the planning project for a builder, else the nearest
    /// fx.yaml above the workflow file.
    fn home(&self) -> Result<Project> {
        if self.is_builder() || is_inline_call_source(&self.workflow.source) {
            Ok(self.project.clone())
        } else {
            Project::find(&self.workflow.path)
        }
    }
}

/// Steps 1 and 2: the planning project and the workflow.
fn load(
    target: &str,
    cwd: &Path,
    arguments: &IndexMap<String, String>,
    host: &mut dyn NodeHost,
) -> Result<LoadedTarget> {
    let parsed = Target::parse(target);
    let start = match &parsed {
        Target::Workflow(text)
            if matches!(
                Path::new(text).extension().and_then(|s| s.to_str()),
                Some("yaml" | "yml")
            ) =>
        {
            absolute(cwd, text)
        }
        _ => cwd.to_path_buf(),
    };
    let project = Project::find(&start)?;
    match parsed {
        Target::Builder { file, function } => {
            if let Err(refusal) = crate::host::Language::of_module(&file) {
                return Err(Error::plan(format!("{file}:{function}: {refusal}")));
            }
            host.open_project(&project.root, &project.document.sources)
                .map_err(Error::from)?;
            let path = absolute(cwd, &file);
            if !path.is_file() {
                return Err(Error::plan(format!("no builder file {file}")));
            }
            let relative = relative_inside(&project.root, &path).ok_or_else(|| {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| file.clone());
                Error::plan(format!("{name} is outside the project"))
            })?;
            let built = host
                .build(&BuildParams {
                    path: relative.clone(),
                    function: function.clone(),
                    arguments: arguments.clone(),
                    cwd: cwd.to_string_lossy().into_owned(),
                })
                .map_err(|failure| match failure {
                    HostFailure::Rpc(error) => Error::plan(error.message),
                    unavailable => Error::from(unavailable),
                })?;
            let source = format!("{relative}:{function}");
            let document = crate::docs::workflow::parse_workflow(&built.document, &source)?;
            let resolved = resolve_path(&path);
            let anchor = project.root.join(&built.takes_anchor);
            let anchor = if !built.takes_anchor.is_empty()
                && !Path::new(&built.takes_anchor).has_root()
                && relative_inside(&project.root, &anchor).is_some()
            {
                anchor
            } else {
                resolved.clone()
            };
            let takes_folder = anchor
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| project.root.clone());
            Ok(LoadedTarget {
                project,
                workflow: LoadedWorkflow {
                    document: built.document,
                    workflow: Rc::new(document),
                    source,
                    path: resolved,
                },
                builder_takes: Some(takes_folder),
            })
        }
        Target::Workflow(text) => {
            let path = find_workflow(&text, &project, cwd)?;
            let label = if is_workflow_file(&text) {
                text.clone()
            } else {
                search_label(&project, &path)
            };
            let workflow = crate::docs::workflow::load_workflow(&path, &label, &label)?;
            Ok(LoadedTarget {
                project,
                workflow,
                builder_takes: None,
            })
        }
    }
}

/// The plan-digest source of a workflow file: its path relative to its home, POSIX.
fn workflow_source(home: &Project, path: &Path) -> String {
    relative_inside(&home.root, path).unwrap_or_else(|| {
        path.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    })
}

/// Reads `<root>/fx.lock`; an absent file is an empty lock (and is not opened).
pub(crate) fn read_lock_at(root: &Path) -> Result<LockFile> {
    if std::fs::symlink_metadata(root.join(crate::docs::lock::LOCK_FILE)).is_err() {
        return Ok(LockFile::default());
    }
    crate::docs::lock::read_lock(root)
}

/// Sets up a plan (module doc).
pub fn make_planner(request: &PlanRequest, host: &mut dyn NodeHost) -> Result<Planner> {
    let mut planner = make_planner_with_routes(request, host, None)?;
    planner.routes.check_video_inputs(true);
    Ok(planner)
}

/// Resolve a run's workflow ID and source without requiring its original input options.
pub fn workflow_record_target(
    request: &PlanRequest,
    host: &mut dyn NodeHost,
) -> Result<(String, String)> {
    let loaded = load(&request.target, &request.cwd, &request.arguments, host)?;
    let source = if loaded.is_builder() {
        loaded.workflow.source.clone()
    } else {
        workflow_source(&loaded.home()?, &loaded.workflow.path)
    };
    Ok((loaded.workflow.workflow.id.clone(), source))
}

/// The routes and optional defaults already admitted by a trusted application.
#[derive(Clone, Copy)]
pub struct BoundRoutes<'a> {
    pub catalog: &'a RouteTable,
    pub defaults: &'a BTreeMap<String, String>,
}

/// Plan an authored workflow using only the application's admitted routes. Project selectors
/// and provider preferences still select candidates, but project provider definitions cannot
/// supply a replacement for a host binding.
pub fn make_bound_planner(
    request: &PlanRequest,
    host: &mut dyn NodeHost,
    bound: BoundRoutes<'_>,
) -> Result<Planner> {
    make_planner_with_routes(request, host, Some(bound))
}

fn make_planner_with_routes(
    request: &PlanRequest,
    host: &mut dyn NodeHost,
    bound: Option<BoundRoutes<'_>>,
) -> Result<Planner> {
    let cwd = request.cwd.as_path();
    // 0. A builder takes no input flags; refuse before running it.
    if let Target::Builder { .. } = Target::parse(&request.target)
        && let Some(first) = request.rest.first()
    {
        return Err(Error::usage(format!(
            "unknown flag {first}; a builder takes its arguments as --arg"
        )));
    }
    // 1, 2. The planning project and the workflow.
    let loaded = load(&request.target, cwd, &request.arguments, host)?;
    // 3. The inputs schema; `$ref` files are relative to the home.
    let schema = {
        let mut home_root: Option<PathBuf> =
            loaded.is_builder().then(|| loaded.project.root.clone());
        let workflow_path = loaded.workflow.path.clone();
        let mut resolve = |reference: &str| -> Result<Value> {
            let root = match &home_root {
                Some(root) => root.clone(),
                None => {
                    let root = Project::find(&workflow_path)?.root;
                    home_root = Some(root.clone());
                    root
                }
            };
            crate::inputs::resolve_ref(&root, reference)
        };
        crate::inputs::compile_inputs(&loaded.workflow.workflow.inputs, Some(&mut resolve))?
    };
    // 4. Input flags, then the inputs.
    let flags = if loaded.is_builder() {
        IndexMap::new()
    } else {
        crate::inputs::flags::parse_input_flags(&schema, &request.rest, &request.target)?
    };
    let files: Vec<(PathBuf, String)> = request
        .input_files
        .iter()
        .map(|file| (absolute(cwd, file), file.clone()))
        .collect();
    let inputs = crate::inputs::bind::load_inputs(&schema, &files, flags, cwd)?;
    complete_planner(request, loaded, schema, inputs, host, true, bound)
}

/// Settings for one managed image generation. The prompt is literal text.
pub struct ImageCall<'a> {
    pub prompt: &'a str,
    pub route: Option<&'a str>,
    pub background: Option<&'a str>,
    pub size: Option<&'a str>,
}

/// The text-based generation capabilities supported by engine-owned one-shot calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GenerationCapability {
    Image,
    Video,
    Text,
}

impl GenerationCapability {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "image.generate" => Some(Self::Image),
            "video.generate" => Some(Self::Video),
            "text.generate" => Some(Self::Text),
            _ => None,
        }
    }

    /// The standard capability name used to select a route.
    pub fn name(self) -> &'static str {
        match self {
            Self::Image => "image.generate",
            Self::Video => "video.generate",
            Self::Text => "text.generate",
        }
    }

    /// The primary named output of the one-shot workflow.
    pub fn output(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Video => "video",
            Self::Text => "text",
        }
    }
}

/// A one-shot generation request. Inputs are standard capability settings and remain literal.
pub struct GenerationCall<'a> {
    pub capability: GenerationCapability,
    pub route: Option<&'a str>,
    pub inputs: &'a serde_json::Map<String, Value>,
    pub export: Option<crate::builtins::image_encode::ImageExport>,
}

impl ImageCall<'_> {
    fn inputs(&self) -> serde_json::Map<String, Value> {
        let mut inputs = serde_json::Map::from_iter([("prompt".into(), Value::from(self.prompt))]);
        for (name, value) in [("background", self.background), ("size", self.size)] {
            if let Some(value) = value {
                inputs.insert(name.into(), Value::from(value));
            }
        }
        inputs
    }
}

/// Constructs the engine-owned workflow in memory and plans it in the working directory's
/// project. Binding the prompt as data keeps its contents out of the expression grammar.
pub fn make_image_call_planner(
    request: &PlanRequest,
    call: ImageCall<'_>,
    host: &mut dyn NodeHost,
) -> Result<Planner> {
    make_call_planner(
        request,
        GenerationCall {
            capability: GenerationCapability::Image,
            route: call.route,
            inputs: &call.inputs(),
            export: None,
        },
        host,
    )
}

/// Plans an inline capability in the working directory's project.
pub fn make_call_planner(
    request: &PlanRequest,
    call: GenerationCall<'_>,
    host: &mut dyn NodeHost,
) -> Result<Planner> {
    let mut planner = call_planner(
        request,
        call,
        Project::find(&request.cwd)?,
        host,
        true,
        None,
    )?;
    planner.routes.check_video_inputs(true);
    Ok(planner)
}

/// Plan a one-shot CLI call using normal project selector defaults and admitted host routes.
pub fn make_bound_call_planner(
    request: &PlanRequest,
    call: GenerationCall<'_>,
    host: &mut dyn NodeHost,
    bound: BoundRoutes<'_>,
) -> Result<Planner> {
    call_planner(
        request,
        call,
        Project::find(&request.cwd)?,
        host,
        true,
        Some(bound),
    )
}

/// Plans a one-shot call in the trusted caller's private directory. Its configuration is
/// fixed to projectless defaults and the supplied routes.
pub fn make_host_image_call_planner(
    cwd: &Path,
    routes: RouteTable,
    max_usd: Option<Usd>,
    call: ImageCall<'_>,
) -> Result<Planner> {
    make_host_call_planner(
        cwd,
        routes,
        max_usd,
        GenerationCall {
            capability: GenerationCapability::Image,
            route: call.route,
            inputs: &call.inputs(),
            export: None,
        },
    )
}

/// Plans an inline capability using only the routes supplied by the trusted caller.
pub fn make_host_call_planner(
    cwd: &Path,
    routes: RouteTable,
    max_usd: Option<Usd>,
    call: GenerationCall<'_>,
) -> Result<Planner> {
    let request = PlanRequest {
        cwd: cwd.to_owned(),
        builtin_routes: routes,
        max_usd,
        ..PlanRequest::default()
    };
    let project = Project {
        root: cwd.to_owned(),
        document: Default::default(),
        has_file: false,
    };
    call_planner(
        &request,
        call,
        project,
        &mut crate::host::NoHost,
        false,
        None,
    )
}

fn call_planner(
    request: &PlanRequest,
    call: GenerationCall<'_>,
    project: Project,
    host: &mut dyn NodeHost,
    read_project_lock: bool,
    bound: Option<BoundRoutes<'_>>,
) -> Result<Planner> {
    let (uses, source) = match call.capability {
        GenerationCapability::Image
            if call
                .inputs
                .get("output_format")
                .is_some_and(|v| !v.is_null()) =>
        {
            ("fx/image.generate@2", INLINE_IMAGE_SOURCE)
        }
        GenerationCapability::Image => ("fx/image.generate@1", INLINE_IMAGE_SOURCE),
        GenerationCapability::Video => ("fx/video.generate@1", INLINE_VIDEO_SOURCE),
        GenerationCapability::Text => ("fx/text.generate@1", INLINE_TEXT_SOURCE),
    };
    let output = call.capability.output();
    let mut step = json!({ "uses": uses, "with": {} });
    if let Some(route) = call.route {
        step["route"] = Value::from(route);
    }
    if call.capability == GenerationCapability::Video {
        step["requires"] = json!(["text_to_video"]);
    }
    let mut input_schema = json!({ "prompt": { "type": "string" } });
    let mut given = IndexMap::new();
    let mut provider_options = None;
    step["with"]["prompt"] = Value::from("${{ inputs.prompt }}");
    for (name, value) in call.inputs {
        let schema = match (call.capability, name.as_str()) {
            (_, "prompt") | (GenerationCapability::Text, "system") => json!({ "type": "string" }),
            // These settings have a constrained vocabulary. Store them inline to preserve
            // the legacy image workflow identity.
            (GenerationCapability::Image, "size" | "background" | "output_format") => {
                if let Some(literal) = value.as_str().filter(|s| !s.contains("${{")) {
                    step["with"][name] = Value::from(literal);
                } else if !value.is_null() {
                    return Err(Error::input(format!("{name} needs literal text")));
                }
                continue;
            }
            (GenerationCapability::Video, "duration") => {
                json!({ "type": "number", "exclusive_minimum": 0 })
            }
            (GenerationCapability::Video, "aspect_ratio" | "resolution") => {
                json!({ "type": "string" })
            }
            (_, "provider_options") => {
                if value.is_object() {
                    provider_options = Some(value);
                    step["with"][name] = Value::from("${{ tables.provider_options }}");
                } else if !value.is_null() {
                    return Err(Error::input("provider_options needs an object"));
                }
                continue;
            }
            _ => {
                return Err(Error::input(format!(
                    "{} one-shot calls do not accept {name}",
                    call.capability.name()
                )));
            }
        };
        if !value.is_null() {
            input_schema[name] = schema;
            given.insert(name.clone(), value.clone());
            step["with"][name] = Value::from(format!("${{{{ inputs.{name} }}}}"));
        }
    }
    let mut document = json!({
        "fx": "workflow/v1",
        "id": format!("fx-call-{output}-generate"),
        "title": format!("Generate {output}"),
        "inputs": input_schema,
        "steps": { "generate": step },
        "outputs": { output: format!("${{{{ steps.generate.outputs.{output} }}}}") }
    });
    if let Some(export) = call.export {
        if call.capability != GenerationCapability::Image
            || call
                .inputs
                .get("output_format")
                .and_then(Value::as_str)
                .is_some_and(|v| v != "png")
        {
            return Err(Error::input(
                "WebP export requires image.generate with PNG output",
            ));
        }
        let mut settings = json!(export);
        settings["image"] = json!("${{ steps.generate.outputs.image }}");
        document["steps"]["encode"] = json!({"uses":"fx/image.encode@1", "with":settings});
        document["outputs"]["image"] = json!("${{ steps.encode.outputs.image }}");
    }
    if let Some(options) = provider_options {
        // Table values are JSON data, so provider-specific options can contain nested
        // objects, arrays and expression-like strings.
        document["tables"] = json!({ "provider_options": options });
    }
    let workflow = parse_workflow(&document, source)?;
    let schema = crate::inputs::compile_inputs(&workflow.inputs, None)?;
    let inputs = crate::inputs::bind::load_inputs(&schema, &[], given, &request.cwd)?;
    let loaded = LoadedTarget {
        project,
        workflow: LoadedWorkflow {
            document,
            workflow: Rc::new(workflow),
            source: source.into(),
            path: PathBuf::new(),
        },
        builder_takes: None,
    };
    complete_planner(
        request,
        loaded,
        schema,
        inputs,
        host,
        read_project_lock,
        bound,
    )
}

fn bound_catalog(
    catalog: &RouteTable,
    builtins: &RouteTable,
    planning: &Project,
    home: &Project,
    extra: &[(PathBuf, String)],
) -> Result<RouteTable> {
    let mut base = builtins.clone();
    base.overlay(catalog.clone());
    for (project, extra) in [(planning, extra), (home, &[][..])] {
        for provider in &project.document.providers {
            if catalog
                .entries
                .values()
                .any(|route| route.provider == provider.name)
            {
                return Err(Error::route(format!(
                    "the project cannot override attached host provider {}",
                    provider.name
                )));
            }
        }
        if project.document.route_tables.is_empty() && extra.is_empty() {
            continue;
        }
        let authored = crate::routes::load_catalog(project, &base, extra)?;
        for (key, route) in &catalog.entries {
            if authored
                .entries
                .get(key)
                .is_some_and(|entry| entry != route)
            {
                return Err(Error::route(format!(
                    "the project cannot override attached host route {} for {}",
                    route.id(),
                    route.capability
                )));
            }
        }
    }
    Ok(catalog.clone())
}

fn complete_planner(
    request: &PlanRequest,
    loaded: LoadedTarget,
    schema: Value,
    inputs: RootInputs,
    host: &mut dyn NodeHost,
    read_project_lock: bool,
    bound: Option<BoundRoutes<'_>>,
) -> Result<Planner> {
    let cwd = request.cwd.as_path();
    // 5. The planning project's adapters; the home, its lock, the registry.
    let home = loaded.home()?;
    let LoadedTarget {
        mut project,
        mut workflow,
        builder_takes,
    } = loaded;
    let inline = is_inline_call_source(&workflow.source);
    if builder_takes.is_none() && !inline {
        workflow.source = workflow_source(&home, &workflow.path);
    }
    if bound.is_none() {
        crate::adapters::load_declared(&mut project, host)?;
    }
    let locks = if read_project_lock {
        read_lock_at(&home.root)?
    } else {
        LockFile::default()
    };
    let mut registry = Registry::new(
        home.root.clone(),
        home.document.sources.clone(),
        locks,
        IndexMap::new(),
    );
    registry.configure_routing(&home, &project);
    if let Some(bound) = bound {
        registry.add_route_defaults(bound.defaults);
    }
    host.open_project(&home.root, &home.document.sources)
        .map_err(Error::from)?;
    // 6. The route catalog.
    let extra: Vec<(PathBuf, String)> = request
        .routes
        .iter()
        .map(|file| (absolute(cwd, file), file.clone()))
        .collect();
    let routes = if let Some(bound) = bound {
        bound_catalog(
            bound.catalog,
            &request.builtin_routes,
            &project,
            &home,
            &extra,
        )?
    } else {
        crate::routes::load_catalog(&project, &request.builtin_routes, &extra)?
    };
    // 7. The takes file.
    let (takes_path, takes) = if inline {
        (PathBuf::new(), Takes::new())
    } else {
        let folder = match builder_takes {
            Some(folder) => folder,
            None if home.root != project.root => project.root.clone(),
            None => workflow
                .path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| home.root.clone()),
        };
        let path = crate::docs::takes::takes_path(&folder, &workflow.workflow.id);
        let label = relative_inside(&project.root, &path).unwrap_or_else(|| {
            path.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        });
        let takes = crate::docs::takes::read_takes(&path, &label)?;
        (path, takes)
    };
    Ok(Planner {
        cwd: cwd.to_path_buf(),
        project,
        home,
        workflow: Rc::new(workflow),
        input_schema: schema,
        inputs,
        routes,
        takes,
        takes_path,
        registry,
        results: IndexMap::new(),
        max_usd: request.max_usd,
        fresh_id: None,
    })
}

/// Loads only the target's workflow, as `schema` and `doctor` need it (no inputs): steps 1 and 2
/// of [`make_planner`]. Returns the planning project and the workflow, whose `source` is its
/// plan-digest key. The workflow's home is the planning project for a builder, else
/// `Project::find(&workflow.path)`; the host is pointed at that home.
pub fn load_target(
    target: &str,
    cwd: &Path,
    arguments: &IndexMap<String, String>,
    host: &mut dyn NodeHost,
) -> Result<(Project, Rc<LoadedWorkflow>)> {
    let loaded = load(target, cwd, arguments, host)?;
    let home = loaded.home()?;
    let LoadedTarget {
        project,
        mut workflow,
        builder_takes,
    } = loaded;
    if builder_takes.is_none() {
        workflow.source = workflow_source(&home, &workflow.path);
    }
    host.open_project(&home.root, &home.document.sources)
        .map_err(Error::from)?;
    Ok((project, Rc::new(workflow)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets() {
        assert_eq!(
            Target::parse("builders/b.py:build"),
            Target::Builder {
                file: "builders/b.py".into(),
                function: "build".into()
            }
        );
        assert_eq!(
            Target::parse("b.py:bad-name"),
            Target::Workflow("b.py:bad-name".into())
        );
        assert_eq!(Target::parse("x.py"), Target::Workflow("x.py".into()));
        assert_eq!(
            Target::parse("workflows/f.yaml:x"),
            Target::Workflow("workflows/f.yaml:x".into())
        );
        assert_eq!(Target::parse("case"), Target::Workflow("case".into()));
        assert_eq!(
            Target::parse("a:b.py:_f1"),
            Target::Builder {
                file: "a:b.py".into(),
                function: "_f1".into()
            }
        );
        for file in [
            "workflows/build.ts",
            "b.mts",
            "b.js",
            "b.mjs",
            "a:b.ts",
            "b.tsx",
            "b.cts",
            "b.cjs",
            "types.d.ts",
        ] {
            assert_eq!(
                Target::parse(&format!("{file}:build")),
                Target::Builder {
                    file: file.into(),
                    function: "build".into()
                },
                "{file}"
            );
        }
        for text in [
            "b.ts:bad-name",
            "b.ts",
            "b.rb:build",
            "b.TS:build",
            "b.ts:$x",
        ] {
            assert_eq!(Target::parse(text), Target::Workflow(text.into()), "{text}");
        }
    }

    #[test]
    fn workflow_file_suffixes() {
        assert!(is_workflow_file("a.yaml"));
        assert!(is_workflow_file("w/a.yml"));
        assert!(is_workflow_file("a.json"));
        assert!(!is_workflow_file("a.YAML"));
        assert!(!is_workflow_file(".yaml"));
        assert!(!is_workflow_file("case"));
    }

    #[test]
    fn inline_video_plan_binds_literal_settings_and_uses_the_standard_port() {
        let root = tempfile::tempdir().unwrap();
        let routes = RouteTable::from_document(
            &json!({
                "fx": "routes/v1",
                "routes": [{
                    "capability": "video.generate", "route": "motion-b@acme",
                    "features": ["text_to_video"], "price": {"usd": 0.2}
                }]
            }),
            "routes.yaml",
        )
        .unwrap();
        let inputs = json!({
            "prompt": "./prompt.txt",
            "duration": 1.25,
            "resolution": "${{ inputs.unknown }}",
            "provider_options": {"acme": {"labels": ["${{ inputs.unknown }}"]}}
        });
        let mut planner = make_host_call_planner(
            root.path(),
            routes,
            None,
            GenerationCall {
                capability: GenerationCapability::Video,
                route: Some("motion-b@acme"),
                inputs: inputs.as_object().unwrap(),
                export: None,
            },
        )
        .unwrap();
        assert!(planner.is_inline_call());
        assert_eq!(planner.workflow.source, INLINE_VIDEO_SOURCE);
        assert_eq!(
            planner.workflow.document["outputs"]["video"],
            "${{ steps.generate.outputs.video }}"
        );
        let plan = crate::plan::make_plan(
            &mut planner,
            &mut crate::host::NoHost,
            None,
            &crate::host::NoCache,
        )
        .unwrap();
        assert!(plan.ok(), "{:?}", plan.problems);
        let step = plan.expansion.ordered().next().unwrap();
        for (key, expected) in inputs.as_object().unwrap() {
            assert_eq!(step.with[key].plain().as_ref(), Some(expected), "{key}");
        }
    }
}
