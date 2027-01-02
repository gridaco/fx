//! `doctor [TARGET]`: without a target, `engine    grida-fx <version>`, the Python host line
//! (`python    <interpreter> (grida <sdk_version>)`, or why it cannot host nodes: see below) and
//! the TypeScript host line (`node      <node> (@grida/fx <sdk_version>)`, what Node answered, or
//! why it cannot host);
//! with a target, the workflow is loaded (no inputs needed, FX), the routes its paid steps use are
//! listed (`uses` lines, below), every project node type it uses (depth-first, groups after their
//! members' group, not descending into used workflows) is resolved (`missing   <uses>:
//! <problem>`), and each declared tool printed `format!("tool      {name:12} {path or NOT
//! FOUND}")`. Exit 1 when anything is missing or a route the target uses cannot be served.
//!
//! The engine, Python and Node lines come first, with or without a target. The Python line names
//! the interpreter the home project's node host would use (the home's `.venv`, then the planning
//! project's; relative to the home when it is one of those, else as configured), asks it for its
//! version once (`host::locate::probe`), and says:
//! - `python    <interpreter> (grida <version>)`: the host started and reported its `grida`;
//! - `… too old (<version>; FX needs 3.11+)`: the interpreter is older than Python 3.11, which the
//!   host needs (spec/protocol.md §1); it is not started;
//! - `… no grida`: the interpreter runs but cannot import `grida`; it is not started;
//! - `… NOT FOUND`: no program by that name or path;
//! - `… cannot start: <sentence>`: the host was started and failed (a protocol mismatch, …).
//!
//! The Node line names the Node the home project's TypeScript host would use (`GRIDA_FX_NODE`,
//! else `GRIDA_FX_SDK_NODE`, else `node`; as configured), asks it about itself once, and says:
//! - `… NOT FOUND`: no program by that name or path;
//! - `… too old (<version>; FX needs 24+)`: a Node before 24 (spec/protocol.md §1); not started;
//! - `… not Node.js 24+`: a program without `module.registerHooks` (Bun, Deno); not started.
//!
//! Otherwise the TypeScript host is started only for a project with a `package.json` (in the home
//! or the planning project): its host program may come from a `node_modules` above the project,
//! which a project without one never asked for. Without one, the line is what Node answered:
//! `node      <node> (Node <version>)`, or `node      <node>` when it gave no answer. With one:
//! - `node      <node> (@grida/fx <version>)`: the host started and reported its `@grida/fx`;
//! - `… no @grida/fx`: no `@grida/fx` is found from the home, nor from the planning project, nor
//!   one that started the engine;
//! - `… cannot start: <sentence>`: the host could not start (a `@grida/fx` too old to host, a
//!   protocol mismatch, …).
//!
//! These lines are information and do not set the exit status: a workflow whose node types need
//! a host stops doctor with the host's sentence (exit 2) when they are resolved, and a module the
//! host could not load is a `missing` line. Steps are visited in declaration order, each group
//! before its members; built-ins and repeated `uses` are skipped.
//!
//! **The target's routes** (with a target, after the host lines): one line per route its paid
//! steps use, sorted by capability, then id, each with the number of steps using it (a repeated
//! step counts once): `uses      <capability> <model@provider> <state> (<n> steps)`, `<state>`
//! as on `route` lines below. Every step is visited, members of groups and the steps of used
//! workflows included (each use of a workflow counts its steps again; a workflow already being
//! visited is not entered again); `at: plan` steps, which never pay, are skipped. A step's route
//! is chosen as planning chooses it (spec/identity.md §7): its `route:` when its type calls one
//! capability, else the capability's `routes:` default in fx.yaml (the home's, then the planning
//! project's). Bare models use independently merged `provider_preferences` and the core's
//! exact metadata lookup, with safe configuration sources shown beside the resolved route.
//! A `routing` line clarifies that input-dependent settings and remote model availability are
//! not verified. Neither selector: `uses      <capability> no route (<n> steps)`; a route the catalog does
//! not hold for the capability: `… <id> not in the catalog (<n> steps)`. A node type that does
//! not resolve adds no line. Any state but `servable` makes doctor exit 1, as a live run could
//! not make that step's calls. Routes need no inputs: they are written in the workflow and
//! fx.yaml.
//!
//! **Providers** (spec/providers.md §1, §3), after the engine and host lines (and the target's
//! routes) and before the `tool` and `missing` lines, for the **planning** project (the one found
//! from where the command runs; with a target, the project planning would use). These diagnostics
//! use local settings. A target's selected missing model may also use metadata discovery:
//! - the variables the planning project's provider declarations name (FX's own and its
//!   `providers:`) are read as a live run reads them (the process environment, then the planning
//!   project's `.env` unless `GRIDA_FX_DISABLE_DOTENV=1`). A `.env` that is refused prints
//!   `keys      <sentence>` (the sentence names the file, the variable and the line, never a
//!   value) and the rest is reported from the process environment alone; each base-URL
//!   variable that is refused prints `keys      <VARIABLE>: <sentence>` (or `… holds a
//!   credential`). Either makes doctor exit 1, as either stops a live run;
//! - after valid `.env` input, eligible missing built-in keys are checked in Grida's store.
//!   A storage refusal prints `keys      <sentence>` without a key or local path and makes
//!   doctor exit 1. This diagnostic lookup is deliberate, unlike live calls' lazy lookup;
//! - one line per built-in declaration, in their order: `key       <VARIABLE> present
//!   (environment)`, `… present (.env)`, `… present (grida)` or `… missing`; eligible missing
//!   stored keys get `hint      grida ai providers configure <provider>` when no prerequisite
//!   was refused. Then one per declaration of the project, in its order:
//!   `provider  <name> <host> <VARIABLE> present (environment)` (or the other explicit-key
//!   states), or `provider  <name> <host> needs no key` for one without a credential, `<host>`
//!   its base URL's host (with a port the URL names), the default's when its variable is refused.
//!   A missing key alone does not change the exit status, unless a route the target uses needs
//!   it (its `uses` line is then not servable). A key's value is never printed;
//! - one line per declaration of the project with an adapter (spec/adapters.md §9), in its order,
//!   each adapter loaded on the node host of its language, pointed at the planning project, as
//!   planning loads it (`grida_fx_core::adapters::load`): `adapter   <name> <path>#<attribute>
//!   version <v>: <capability> (request), <capability> (job)` (`unversioned:` for one without a
//!   version), or `adapter   <name> <path>#<attribute> cannot load: <sentence>`, which makes doctor
//!   exit 1, as planning would refuse the project;
//! - one line per program the user installed (Codex, then Grok Build), found and asked its
//!   version once (`live::installed`, without the declared variables), as a live run would:
//!   `program   <name> <path> (<origin>, <version>)`, `<origin>` being where it was found
//!   (`GRIDA_FX_TOOL_CODEX`, `PATH`, `the ChatGPT app`; `GRIDA_FX_TOOL_GROK`, `PATH`,
//!   `~/.grok/bin`), and `<version>` what Codex names (`no version` when it names none; Grok
//!   Build names its own once started, so its line has none); else `program   <name> not
//!   installed`. These lines do not set the exit status;
//! - one line per route of the planning project's catalog (the built-in table, then `fx.yaml`
//!   `route_tables`), sorted by capability, then id: `route     <capability> <model@provider>
//!   servable`, `… no key (<VARIABLE>)`, `… not installed (codex)` (or `(grok)`), `… too old
//!   (codex <version>; FX needs 0.160.1+)`, `… no version (codex)` or `… no adapter` (no adapter
//!   of the capability on the provider, or none under the `adapter` the route's contract names),
//!   as `live::servable` answers over every provider's adapters built on `live::offline_setup`,
//!   a family's for each provider the planning project declares with one included, and each
//!   project adapter that loaded (`adapter_host::register`, with a launcher that never starts a
//!   host), so a route it serves is `servable` or `no key`. Its routes' contracts are completed
//!   from it as planning completes them.

use crate::cli::DoctorArgs;
use crate::print::{labelled, print_line};
use grida_fx_core::Error;
use grida_fx_core::docs::lock::read_lock;
use grida_fx_core::docs::project::Project;
use grida_fx_core::docs::workflow::{Step, Steps};
use grida_fx_core::host::{HostFailure, Language, NodeHost};
use grida_fx_core::project::load_target;
use grida_fx_core::providers::{Declarations, shown_host};
use grida_fx_core::registry::{Registry, RegistryError, Resolved};
use grida_fx_core::routes::{Route, RouteSelection, RouteTable, load_catalog};
use grida_fx_protocol::{CallKind, DescribeParams};
use grida_fx_providers::installed::Version;
use grida_fx_providers::keys::{Environment, KeyName, KeySource};
use grida_fx_providers::live::{self, Installed, Network, Servable};
use grida_fx_providers::redact::Redactor;
use grida_fx_providers::{Adapters, Endpoints, Keys, RouteRef};
use grida_fx_runtime::adapter_host::{self, Launch, NoLaunch};
use grida_fx_runtime::host::locate::{
    MINIMUM_NODE, MINIMUM_PYTHON, NO_SDK, Probe, node_runtime, python_interpreter,
};
use grida_fx_runtime::host::{LanguageHost, label};
use grida_fx_runtime::tools::{resolve_tool, tool_name};
use indexmap::IndexMap;
use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

pub fn run(args: &DoctorArgs) -> Result<u8, Error> {
    let env = crate::engine::process_env;
    let cwd = super::planning::working_directory()?;
    print_line(&format!(
        "engine    {} {}",
        grida_fx_core::ENGINE_NAME,
        grida_fx_core::ENGINE_VERSION
    ));
    let Some(target) = &args.target else {
        let mut host = crate::print::host();
        let mut project = Project::find(&cwd)?;
        print_line(&python_line(
            host.member(Language::Python),
            &project,
            None,
            &env,
        ));
        print_line(&node_line(
            host.member(Language::TypeScript),
            &project,
            None,
            &env,
        ));
        let adapters = adapter_lines(&mut project, &mut host);
        let providers = Providers::of(&project, &env, adapters)?;
        providers.print();
        print_line(&viewer_line(&project));
        return Ok(u8::from(providers.refused));
    };
    let mut host = crate::print::planning_host(target, &cwd);
    let (mut project, workflow) = load_target(target, &cwd, &IndexMap::new(), &mut host)?;
    let home = super::schema::home_of(target, project.clone(), &workflow)?;
    print_line(&python_line(
        host.member(Language::Python),
        &home,
        Some(&project.root),
        &env,
    ));
    print_line(&node_line(
        host.member(Language::TypeScript),
        &home,
        Some(&project.root),
        &env,
    ));
    let adapters = adapter_lines(&mut project, &mut host);
    let mut providers = Providers::of(&project, &env, adapters)?;
    let mut registry = Registry::new(
        home.root.clone(),
        home.document.sources.clone(),
        read_lock(&home.root)?,
        IndexMap::new(),
    );
    registry.configure_routing(&home, &project);
    host.open_project(&home.root, &home.document.sources)?;
    // The target's routes and the keys first: they need no node host, so they print even when
    // the project's own node types cannot be resolved (no Python with grida, no @grida/fx yet).
    let mut used = UsedRoutes::new();
    used_routes(
        &workflow.workflow.steps,
        &mut registry,
        &mut host,
        &mut Vec::new(),
        &mut used,
    );
    let preparation = crate::models::prepare_used(
        &project,
        &mut providers.catalog,
        &used,
        None,
        false,
        crate::models::MetadataCredentials::Diagnosed {
            settings: providers
                .settings_error
                .as_deref()
                .map_or(Ok((&providers.keys, &providers.endpoints)), Err),
            openrouter_store_error: providers.openrouter_store_error.as_deref(),
            network: Network::from_env(&env),
        },
    );
    let (uses, unservable) = uses_lines(
        &used,
        &providers.catalog,
        &providers.keys,
        &providers.installed,
    );
    for line in &uses {
        print_line(line);
    }
    if used.keys().any(|(_, selection)| {
        selection
            .as_ref()
            .is_some_and(|selection| !selection.is_qualified())
    }) {
        print_line(&labelled(
            "routing",
            "configuration only; plan checks input-dependent settings; remote model availability is not verified",
        ));
    }
    providers.print();
    let mut missing = usize::from(providers.refused);
    if let Err(error) = preparation {
        print_line(&labelled("models", &error.message));
        missing += 1;
    }
    let mut lines = Vec::new();
    let mut seen = HashSet::new();
    for step in all_steps(&workflow.workflow.steps) {
        let Some(uses) = &step.uses else { continue };
        if is_builtin(uses) || !seen.insert(uses.clone()) {
            continue;
        }
        match registry.node_type(uses, &mut host) {
            Ok(Resolved::Node(resolved)) => {
                for entry in &resolved.spec.tools {
                    let name = tool_name(entry);
                    let found = resolve_tool(name, &env);
                    let shown = found
                        .as_ref()
                        .map_or_else(|| "NOT FOUND".to_string(), |p| p.display().to_string());
                    lines.push(format!("tool      {name:12} {shown}"));
                    missing += usize::from(found.is_none());
                }
            }
            Ok(Resolved::Workflow(_)) => {}
            Err(RegistryError::Problem(problem)) => {
                lines.push(format!("missing   {uses}: {problem}"));
                missing += 1;
            }
            Err(RegistryError::Fatal(error)) => return Err(error),
        }
    }
    for line in &lines {
        print_line(line);
    }
    print_line(&viewer_line(&project));
    Ok(u8::from(missing > 0 || unservable))
}

fn viewer_line(project: &Project) -> String {
    let display = project.document.viewer.display;
    let source = if project.has_file {
        "fx.yaml; omitted settings default to true"
    } else {
        "defaults; no fx.yaml"
    };
    labelled(
        "viewer",
        &format!(
            "display: workflow_inputs={}, workflow_outputs={}, notes={} ({source})",
            display.workflow_inputs, display.workflow_outputs, display.notes,
        ),
    )
}

/// The capability a paid step calls and the route id chosen for it (`None`: no route), with the
/// number of steps (module doc, "The target's routes").
pub(crate) type UsedRoutes = BTreeMap<(String, Option<RouteSelection>), usize>;

/// Counts into `used` the routes the paid steps of `steps` use, entering used workflows
/// (`within` holds the ones being visited). A node type that does not resolve, for whatever
/// reason, is skipped: the node-type lines after the keys report it.
pub(crate) fn used_routes(
    steps: &Steps,
    registry: &mut Registry,
    host: &mut dyn NodeHost,
    within: &mut Vec<String>,
    used: &mut UsedRoutes,
) {
    for step in all_steps(steps) {
        let Some(uses) = &step.uses else { continue };
        if step.at_plan {
            continue;
        }
        match registry.node_type(uses, host) {
            Ok(Resolved::Node(resolved)) => {
                let calls = resolved.spec.capability_calls(&IndexMap::new());
                for capability in calls.keys() {
                    count_route(used, &step, registry, capability, calls.len());
                }
            }
            Ok(Resolved::Workflow(loaded)) => {
                if within.contains(uses) {
                    continue;
                }
                within.push(uses.clone());
                used_routes(&loaded.workflow.steps, registry, host, within, used);
                within.pop();
            }
            Err(RegistryError::Problem(_) | RegistryError::Fatal(_)) => {}
        }
    }
}

/// Counts the route `step` uses for `capability`, chosen as planning chooses it: the step's
/// `route:` when its type calls one capability (of `calls`), else fx.yaml's default.
fn count_route(
    used: &mut UsedRoutes,
    step: &Step,
    registry: &Registry,
    capability: &str,
    calls: usize,
) {
    let chosen = registry
        .route_selection(capability, step.route.as_deref(), calls)
        .map(|mut selection| {
            // Qualified choices show only their exact route, so configuration origins must
            // not split identical lines or their step counts. Bare choices display origins.
            if selection.is_qualified() {
                selection.source = grida_fx_core::routes::RoutingSource::Step;
                selection.provider = None;
                selection.provider_source = None;
            }
            selection
        });
    *used.entry((capability.to_string(), chosen)).or_default() += 1;
}

/// One `uses` line per route in `used` (module doc, "The target's routes"), and whether any of
/// them cannot be served.
fn uses_lines(
    used: &UsedRoutes,
    catalog: &RouteTable,
    keys: &Keys,
    installed: &[Installed],
) -> (Vec<String>, bool) {
    let adapters = served_by(keys);
    let mut unservable = false;
    let lines = used
        .iter()
        .map(|((capability, chosen), &count)| {
            let (what, servable) = match chosen {
                None => ("no route".to_string(), false),
                Some(selection) => match catalog.resolve_selector(
                    capability,
                    &selection.selector,
                    selection.provider.as_deref(),
                ) {
                    Ok(route) => {
                        let servable =
                            live::servable(&adapters, keys, installed, &RouteRef::of(route));
                        let served = servable == Servable::Yes;
                        let mut text = format!("{} {}", route.id(), servable_text(servable));
                        if !selection.is_qualified() {
                            text.push_str(&format!(
                                " [model {} from {}; provider {} from {}]",
                                selection.selector,
                                selection.source.as_str(),
                                selection.provider.as_deref().unwrap_or("none"),
                                selection
                                    .provider_source
                                    .map(|source| source.as_str())
                                    .unwrap_or("none"),
                            ));
                        }
                        (text, served)
                    }
                    Err(message)
                        if selection.is_qualified() && message.starts_with("no route ") =>
                    {
                        (format!("{} not in the catalog", selection.selector), false)
                    }
                    Err(message) => (message, false),
                },
            };
            unservable |= !servable;
            let steps = if count == 1 { "step" } else { "steps" };
            labelled("uses", &format!("{capability} {what} ({count} {steps})"))
        })
        .collect();
    (lines, unservable)
}

/// Every adapter a live run with `keys` would register, its project adapters among them, built
/// on `live::offline_setup`: nothing it holds can reach the network or start a host.
fn served_by(keys: &Keys) -> Adapters {
    let setup = live::offline_setup(keys.clone());
    let mut adapters = live::adapters(&setup);
    adapter_host::register(&mut adapters, &setup, |_, _| {
        Arc::new(NoLaunch("doctor starts no adapter host".into())) as Arc<dyn Launch>
    });
    adapters
}

/// The `adapter` lines of `project`'s declarations (module doc, "Providers"), each adapter loaded
/// into its declaration as planning loads it, and whether one cannot be loaded.
fn adapter_lines(project: &mut Project, host: &mut dyn NodeHost) -> (Vec<String>, bool) {
    let declares = |project: &Project| {
        project
            .document
            .providers
            .iter()
            .any(|declaration| declaration.adapter.is_some())
    };
    if !declares(project) {
        return (Vec::new(), false);
    }
    let opened = host
        .open_project(&project.root, &project.document.sources)
        .map_err(|failure| Error::from(failure).message);
    let root = project.root.clone();
    let mut lines = Vec::new();
    let mut failed = false;
    for declaration in &mut project.document.providers {
        let Some(adapter) = &mut declaration.adapter else {
            continue;
        };
        let name = adapter.name();
        let loaded = opened
            .clone()
            .and_then(|()| grida_fx_core::adapters::load(&root, adapter, host));
        let text = match loaded {
            Ok(loaded) => {
                let version = match loaded.version {
                    Some(version) => format!("version {version}"),
                    None => "unversioned".to_string(),
                };
                let served: Vec<String> = loaded
                    .capabilities
                    .iter()
                    .map(|(capability, kind)| {
                        let kind = match kind {
                            CallKind::Request => "request",
                            CallKind::Job => "job",
                        };
                        format!("{capability} ({kind})")
                    })
                    .collect();
                adapter.loaded = Some(loaded);
                format!("{version}: {}", served.join(", "))
            }
            Err(sentence) => {
                failed = true;
                format!("cannot load: {sentence}")
            }
        };
        lines.push(labelled(
            "adapter",
            &format!("{} {name} {text}", declaration.name),
        ));
    }
    (lines, failed)
}

/// How a `route` or `uses` line says whether a live run could serve a route.
fn servable_text(servable: Servable) -> String {
    match servable {
        Servable::Yes => "servable".to_string(),
        Servable::NoKey(variable) => format!("no key ({variable})"),
        Servable::NoAdapter => "no adapter".to_string(),
        Servable::NoProgram(program) => format!("not installed ({program})"),
        Servable::TooOld {
            program,
            version,
            minimum,
        } => format!("too old ({program} {version}; FX needs {minimum}+)"),
        Servable::NoVersion(program) => format!("no version ({program})"),
    }
}

/// The provider lines of the planning project (module doc, "Providers").
#[derive(Debug, Clone)]
struct Providers {
    lines: Vec<String>,
    /// Provider settings or a project adapter were refused: a live run would not start.
    refused: bool,
    settings_error: Option<String>,
    openrouter_store_error: Option<String>,
    /// The keys a live run would have, the programs it would find, and the planning project's
    /// catalog.
    keys: Keys,
    endpoints: Endpoints,
    installed: Vec<Installed>,
    catalog: RouteTable,
}

impl Providers {
    /// Reads the declared variables of `project` through `env` and describes them, its
    /// `adapters` lines and whether one cannot be loaded ([`adapter_lines`]), and the project's
    /// routes. Only a route table that cannot be read is an error.
    fn of(
        project: &Project,
        env: &dyn Fn(&str) -> Option<String>,
        adapters: (Vec<String>, bool),
    ) -> Result<Providers, Error> {
        let mut lines = Vec::new();
        let declarations = project.declarations();
        let dotenv = crate::engine::dotenv_path(&project.root);
        let (environment, dotenv_error) = match Environment::read(env, Some(&dotenv), &declarations)
        {
            Ok(environment) => (environment, None),
            Err(sentence) => {
                lines.push(dotenv_refusal(&sentence));
                (process_environment(env, &declarations), Some(sentence))
            }
        };
        let mut keys = Keys::from_environment(&environment);
        let (endpoints, _) = Endpoints::each_from_environment(&environment, &keys);
        let store_error = if dotenv_error.is_none() {
            crate::engine::stored_keys(env, &mut keys, &environment, &endpoints, &KeyName::STORED)
                .err()
        } else {
            None
        };
        if let Some(sentence) = &store_error {
            lines.push(labelled("keys", sentence));
        }
        // Recheck every endpoint against newly loaded secrets before showing diagnostics.
        let (endpoints, refusals) = Endpoints::each_from_environment(&environment, &keys);
        lines.extend(refusals.iter().map(|sentence| labelled("keys", sentence)));
        let (adapter_lines, unloaded) = adapters;
        let refused = !lines.is_empty() || unloaded;
        let settings_error = dotenv_error.or_else(|| refusals.into_iter().next());
        let openrouter_store_error = store_error.filter(|_| {
            keys.get(KeyName::OpenRouter).is_none()
                && crate::engine::store_eligible(env, &endpoints, KeyName::OpenRouter)
        });
        lines.extend(key_lines(&keys));
        if !refused {
            lines.extend(stored_key_hints(env, &keys, &endpoints));
        }
        lines.extend(provider_lines(&keys, &endpoints));
        lines.extend(adapter_lines);
        let installed = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| Error::io("the programs' versions", &error))?
            .block_on(live::installed(&declarations.variables()));
        lines.extend(program_lines(&installed));
        let catalog = load_catalog(project, &crate::engine::builtin_routes()?, &[])?;
        lines.extend(route_lines(&catalog, &keys, &installed));
        Ok(Providers {
            lines,
            refused,
            settings_error,
            openrouter_store_error,
            keys,
            endpoints,
            installed,
            catalog,
        })
    }

    fn print(&self) {
        for line in &self.lines {
            print_line(line);
        }
    }
}

/// The line of a refused `.env`: `keys      <sentence>`, the sentence naming the file (`.env:`
/// is put first when it does not).
fn dotenv_refusal(sentence: &str) -> String {
    if sentence.starts_with(".env") {
        labelled("keys", sentence)
    } else {
        labelled("keys", &format!(".env: {sentence}"))
    }
}

/// The declared variables of the process alone (trimmed; blank is unset), for when the `.env`
/// is refused.
fn process_environment(
    env: &dyn Fn(&str) -> Option<String>,
    declarations: &Declarations,
) -> Environment {
    let values: Vec<(String, String)> = declarations
        .variables()
        .into_iter()
        .filter_map(|name| env(&name).map(|value| (name, value)))
        .collect();
    let pairs: Vec<(&str, &str)> = values
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    Environment::declared(&pairs, declarations)
}

/// Where the key of `provider` came from, as a `key` or `provider` line says it.
fn key_state(keys: &Keys, provider: &str) -> &'static str {
    match keys.source_of(provider) {
        Some(KeySource::Environment) => "present (environment)",
        Some(KeySource::DotEnv) => "present (.env)",
        Some(KeySource::GridaStore) => "present (grida)",
        None => "missing",
    }
}

/// Missing canonical stored providers can be configured by their credential owner.
fn stored_key_hints(
    env: &dyn Fn(&str) -> Option<String>,
    keys: &Keys,
    endpoints: &Endpoints,
) -> Vec<String> {
    KeyName::STORED
        .into_iter()
        .filter(|key| {
            keys.get(*key).is_none() && crate::engine::store_eligible(env, endpoints, *key)
        })
        .map(|key| {
            labelled(
                "hint",
                &format!("grida ai providers configure {}", key.provider()),
            )
        })
        .collect()
}

/// One `key` line per built-in declaration, in their order: where its key came from, never its
/// value.
fn key_lines(keys: &Keys) -> Vec<String> {
    grida_fx_core::providers::built_in()
        .iter()
        .filter_map(|declaration| {
            let variable = &declaration.credential.as_ref()?.variable;
            let state = key_state(keys, &declaration.name);
            Some(labelled("key", &format!("{variable} {state}")))
        })
        .collect()
}

/// One `provider` line per declaration of the project, in its order (module doc, "Providers"):
/// its base URL's host and where its key came from, never the key.
fn provider_lines(keys: &Keys, endpoints: &Endpoints) -> Vec<String> {
    let redactor = Redactor::new(keys.secrets());
    keys.declarations()
        .declared()
        .iter()
        .map(|declaration| {
            let name = &declaration.name;
            let base = endpoints
                .base(name)
                .unwrap_or(&declaration.base_url.default);
            let key = match &declaration.credential {
                Some(credential) => format!("{} {}", credential.variable, key_state(keys, name)),
                None => "needs no key".to_string(),
            };
            let host = redactor.reason(&shown_host(base));
            labelled("provider", &format!("{name} {host} {key}"))
        })
        .collect()
}

/// One `program` line per program the user installed (module doc, "Providers").
fn program_lines(installed: &[Installed]) -> Vec<String> {
    installed
        .iter()
        .map(|found| {
            let Some(program) = &found.program else {
                return labelled("program", &format!("{} not installed", found.name));
            };
            let version = match &found.version {
                None => String::new(),
                Some(Version::Supported(version) | Version::Older { version, .. }) => {
                    format!(", {version}")
                }
                Some(Version::Unnamed) => ", no version".to_string(),
            };
            let (name, path) = (found.name, program.path.display());
            labelled(
                "program",
                &format!("{name} {path} ({}{version})", program.origin),
            )
        })
        .collect()
}

/// One `route` line per route of `catalog`, sorted by capability, then id.
fn route_lines(catalog: &RouteTable, keys: &Keys, installed: &[Installed]) -> Vec<String> {
    let adapters = served_by(keys);
    let mut routes: Vec<(&str, String, &Route)> = catalog
        .entries
        .values()
        .map(|route| (route.capability.as_str(), route.id(), route))
        .collect();
    routes.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    routes
        .into_iter()
        .map(|(capability, id, route)| {
            let servable = live::servable(&adapters, keys, installed, &RouteRef::of(route));
            let state = servable_text(servable);
            labelled("route", &format!("{capability} {id} {state}"))
        })
        .collect()
}

/// The Python host line (module doc).
fn python_line(
    host: &mut LanguageHost,
    project: &Project,
    planning_root: Option<&Path>,
    env: &dyn Fn(&str) -> Option<String>,
) -> String {
    let interpreter = python_interpreter(&project.root, planning_root, env);
    // Named as the host's messages name it ([`label`]), relative to the planning project when
    // it lies there and outside the home.
    let shown = match interpreter.strip_prefix(&project.root) {
        Err(_) if planning_root.is_some_and(|root| interpreter.starts_with(root)) => {
            crate::print::shown_path(&interpreter, &project.root)
        }
        _ => label(&interpreter, &project.root),
    };
    let opened = host.open_project(&project.root, &project.document.sources);
    if opened.is_ok()
        && let Some(state) = host
            .probe()
            .and_then(|probe| unhostable(Language::Python, &probe))
    {
        return labelled("python", &format!("{shown} {state}"));
    }
    labelled(
        "python",
        &format!("{shown} {}", started(host, opened, "grida")),
    )
}

/// The Node host line (module doc). `planning_root`: the planning project, when it may be
/// another project than `project`, the home.
fn node_line(
    host: &mut LanguageHost,
    project: &Project,
    planning_root: Option<&Path>,
    env: &dyn Fn(&str) -> Option<String>,
) -> String {
    let opened = host.open_project(&project.root, &project.document.sources);
    // Named as the host's messages name it.
    let shown = host
        .program_label()
        .unwrap_or_else(|| label(&node_runtime(env), &project.root));
    let probe = if opened.is_ok() { host.probe() } else { None };
    if let Some(state) = probe
        .as_ref()
        .and_then(|probe| unhostable(Language::TypeScript, probe))
    {
        return labelled("node", &format!("{shown} {state}"));
    }
    // Only a project with a package.json starts the host, whose program may lie above it.
    let typescript = std::iter::once(project.root.as_path())
        .chain(planning_root)
        .any(|root| root.join("package.json").is_file());
    if !typescript {
        return labelled(
            "node",
            &match probe.as_ref().and_then(Probe::version_text) {
                Some(version) => format!("{shown} (Node {version})"),
                None => shown,
            },
        );
    }
    if opened.is_ok()
        && let Some(Err(sentence)) = host.host_program()
        && sentence == NO_SDK
    {
        return labelled("node", &format!("{shown} no @grida/fx"));
    }
    labelled(
        "node",
        &format!("{shown} {}", started(host, opened, "@grida/fx")),
    )
}

/// Starts the host of an opened project and asks it to describe nothing: `(<sdk> <version>)`
/// from its `initialize`, or `cannot start: <sentence>`.
fn started(host: &mut LanguageHost, opened: Result<(), HostFailure>, sdk: &str) -> String {
    let started = opened.and_then(|()| {
        host.describe(&DescribeParams {
            targets: Vec::new(),
            builtins: false,
        })
    });
    match (started, &host.info) {
        (Ok(_), Some(info)) => format!("({sdk} {})", info.host.sdk_version),
        (Err(HostFailure::Unavailable(sentence)), _) => format!("cannot start: {sentence}"),
        (Err(HostFailure::Rpc(error)), _) => format!("cannot start: {}", error.message),
        (Ok(_), None) => "NOT FOUND".to_string(),
    }
}

/// Why the program that answered `probe` cannot host `language`'s nodes, so it is not started:
/// `NOT FOUND`; `too old (<version>; FX needs 3.11+)` or `(…; FX needs 24+)`; `no grida`
/// (Python) or `not Node.js 24+` (Node); `None` when it may.
fn unhostable(language: Language, probe: &Probe) -> Option<String> {
    let (minimum, not_ready) = match language {
        Language::Python => {
            let (major, minor) = MINIMUM_PYTHON;
            (format!("{major}.{minor}+"), "no grida".to_string())
        }
        Language::TypeScript => (
            format!("{MINIMUM_NODE}+"),
            format!("not Node.js {MINIMUM_NODE}+"),
        ),
    };
    match probe {
        Probe::Missing => Some("NOT FOUND".to_string()),
        Probe::Answered { .. } if probe.is_too_old(language) => Some(format!(
            "too old ({}; FX needs {minimum})",
            probe.version_text().unwrap_or_default()
        )),
        Probe::Answered { ready: false, .. } => Some(not_ready),
        Probe::Answered { .. } | Probe::Unknown => None,
    }
}

/// Every step, depth-first: each step, then a group's members.
fn all_steps(steps: &Steps) -> Vec<Rc<Step>> {
    let mut found = Vec::new();
    for step in steps.values() {
        found.push(step.clone());
        if let Some(members) = &step.steps {
            found.extend(all_steps(members));
        }
    }
    found
}

/// `fx/<name>@<major>`: a built-in, which needs no host and no tool.
fn is_builtin(uses: &str) -> bool {
    let Some((name, major)) = uses
        .strip_prefix("fx/")
        .and_then(|rest| rest.rsplit_once('@'))
    else {
        return false;
    };
    let word = |w: &str| {
        w.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
            && w.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    };
    !major.is_empty() && major.bytes().all(|b| b.is_ascii_digit()) && name.split('.').all(word)
}

#[cfg(test)]
mod tests {
    use super::*;
    use grida_fx_core::docs::workflow::ViewSetting;
    use grida_fx_core::providers::{BaseUrl, Credential, Declaration};
    use grida_fx_providers::KeyName;

    fn step(uses: Option<&str>, members: Option<Vec<(&str, Rc<Step>)>>) -> Rc<Step> {
        Rc::new(Step {
            notes: Default::default(),
            uses: uses.map(str::to_string),
            steps: members.map(|m| {
                Rc::new(
                    m.into_iter()
                        .map(|(name, s)| (name.to_string(), s))
                        .collect::<IndexMap<_, _>>(),
                )
            }),
            with: IndexMap::new(),
            if_: None,
            needs: Vec::new(),
            for_each: None,
            as_: "item".into(),
            key: None,
            max: None,
            matrix: None,
            judges: None,
            on_reject: Default::default(),
            regenerate: None,
            takes: None,
            pick: None,
            asserts: Vec::new(),
            at_plan: false,
            budget: None,
            concurrency: None,
            route: None,
            requires: Vec::new(),
            independent_of: Vec::new(),
            view: ViewSetting::Flag(false),
            preview: None,
            timeout: None,
            title: None,
            description: None,
        })
    }

    #[test]
    fn steps_in_declaration_order_groups_first() {
        let inner = step(
            None,
            Some(vec![
                ("b", step(Some("./nodes/b.py#b"), None)),
                ("c", step(Some("./nodes/c.py#c"), None)),
            ]),
        );
        let steps: Steps = Rc::new(
            [
                ("a".to_string(), step(Some("./nodes/a.py#a"), None)),
                ("group".to_string(), inner),
                ("d".to_string(), step(Some("./w.yaml"), None)),
            ]
            .into_iter()
            .collect(),
        );
        let uses: Vec<Option<String>> = all_steps(&steps).iter().map(|s| s.uses.clone()).collect();
        assert_eq!(
            uses,
            [
                Some("./nodes/a.py#a".to_string()),
                None,
                Some("./nodes/b.py#b".to_string()),
                Some("./nodes/c.py#c".to_string()),
                Some("./w.yaml".to_string()),
            ]
        );
    }

    #[test]
    fn key_lines_name_each_providers_variable_and_where_it_came_from() {
        let value = "fx-made-up-fal-value-41d7";
        let keys = Keys::from_pairs(&[(KeyName::Fal, value)]);
        let lines = key_lines(&keys);
        assert_eq!(
            lines,
            [
                "key       GG_API_KEY missing",
                "key       OPENAI_API_KEY missing",
                "key       OPENROUTER_API_KEY missing",
                "key       FAL_KEY present (environment)",
                "key       TRIPO_API_KEY missing",
                "key       MESHY_API_KEY missing",
                "key       ELEVENLABS_API_KEY missing",
            ]
        );
        assert!(lines.iter().all(|line| !line.contains(value)));
    }

    #[test]
    fn stored_key_source_is_reported_without_its_value() {
        let secret = "fx-made-up-stored-key-31ad";
        let mut keys = Keys::from_pairs(&[]);
        keys.insert_stored(KeyName::Fal, grida_fx_providers::Secret::new(secret));
        let lines = key_lines(&keys);
        assert!(
            lines
                .iter()
                .any(|line| line == "key       FAL_KEY present (grida)")
        );
        assert!(lines.iter().all(|line| !line.contains(secret)));
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn configuration_hints_only_name_missing_eligible_stored_providers() {
        let keys = Keys::from_pairs(&[(KeyName::Fal, "fx-made-up-explicit-key")]);
        let endpoints = Endpoints::default().with_base("openrouter", "https://proxy.acme.test/v1");
        let hints = stored_key_hints(&|_| None, &keys, &endpoints);
        assert!(
            hints
                .iter()
                .any(|hint| hint.ends_with(" configure elevenlabs"))
        );
        assert!(hints.iter().all(|hint| !hint.ends_with(" configure fal")));
        assert!(
            hints
                .iter()
                .all(|hint| !hint.ends_with(" configure openrouter"))
        );
        assert!(
            hints
                .iter()
                .all(|hint| !hint.ends_with(" configure openai"))
        );
        assert!(
            stored_key_hints(
                &|name| (name == "GRIDA_FX_DISABLE_GRIDA_STORE").then(|| "1".into()),
                &keys,
                &endpoints,
            )
            .is_empty()
        );
    }

    #[test]
    fn provider_lines_name_each_declared_providers_host_and_key() {
        let declare = |name: &str, variable: Option<&str>, default: &str| Declaration {
            name: name.into(),
            label: name.into(),
            credential: variable.map(|variable| Credential {
                variable: variable.into(),
                header: "authorization".into(),
                scheme: "Bearer".into(),
            }),
            base_url: BaseUrl {
                variable: Some(format!("{}_BASE_URL", name.to_ascii_uppercase())),
                default: default.into(),
            },
            download_hosts: Vec::new(),
            family: Some("openai-compatible".into()),
            adapter: None,
        };
        let declarations = Declarations::with(&[
            declare("acme", Some("ACME_API_KEY"), "https://api.acme.test/v1"),
            declare("other", Some("OTHER_KEY"), "https://api.other.test"),
            declare("local", None, "http://127.0.0.1:8080/v1"),
        ]);
        let value = "fx-made-up-acme-value-5e2b";
        let environment = Environment::declared(
            &[
                ("ACME_API_KEY", value),
                ("OTHER_BASE_URL", "https://proxy.other.test:8443/v1"),
            ],
            &declarations,
        );
        let keys = Keys::from_environment(&environment);
        let endpoints = Endpoints::from_environment(&environment, &keys).unwrap();
        let lines = provider_lines(&keys, &endpoints);
        assert_eq!(
            lines,
            [
                "provider  acme api.acme.test ACME_API_KEY present (environment)",
                "provider  other proxy.other.test:8443 OTHER_KEY missing",
                "provider  local 127.0.0.1:8080 needs no key",
            ]
        );
        assert!(lines.iter().all(|line| !line.contains(value)));
        // A refused base-URL variable leaves its own provider at its default, and no other.
        let environment = Environment::declared(
            &[
                ("OPENAI_BASE_URL", "http://proxy.example.test"),
                ("ACME_BASE_URL", "http://proxy.acme.test"),
                ("OTHER_BASE_URL", "https://proxy.other.test:8443/v1"),
            ],
            &declarations,
        );
        let keys = Keys::from_environment(&environment);
        let (endpoints, refusals) = Endpoints::each_from_environment(&environment, &keys);
        assert_eq!(
            refusals,
            [
                "OPENAI_BASE_URL: OpenAI base_url must use HTTPS unless it targets a loopback host",
                "ACME_BASE_URL: acme base_url must use HTTPS unless it targets a loopback host",
            ]
        );
        assert_eq!(
            provider_lines(&keys, &endpoints)[..2],
            [
                "provider  acme api.acme.test ACME_API_KEY missing",
                "provider  other proxy.other.test:8443 OTHER_KEY missing",
            ]
        );
        // The built-in `key` lines are unchanged by a declaration.
        assert_eq!(key_lines(&keys).len(), 7);
        assert!(provider_lines(&Keys::none(), &Endpoints::default()).is_empty());

        let value = "fx-test-store-label";
        let declarations = Declarations::with(&[declare(
            "acme",
            None,
            &format!("https://{value}.acme.test/v1"),
        )]);
        let environment = Environment::declared(&[], &declarations);
        let mut keys = Keys::from_environment(&environment);
        keys.insert_stored(
            KeyName::GridaGateway,
            grida_fx_providers::keys::Secret::new(value),
        );
        let (endpoints, refusals) = Endpoints::each_from_environment(&environment, &keys);
        assert_eq!(
            refusals,
            ["providers.acme.base_url.default holds a credential"]
        );
        assert!(
            provider_lines(&keys, &endpoints)
                .iter()
                .all(|line| !line.contains(value))
        );
    }

    #[test]
    fn a_declared_adapter_has_a_line_and_serves_its_routes() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        std::fs::write(
            root.join("fx.yaml"),
            "fx: project/v1\nproviders:\n  acme:\n    credential: { variable: ACME_API_KEY }\n    \
             base_url: { default: \"https://api.acme.test/v1\" }\n    adapter: \
             adapters/acme.py#acme\n  bad:\n    base_url: { default: \"https://bad.test\" }\n    \
             adapter: adapters/missing.py#bad\n",
        )
        .unwrap();
        std::fs::create_dir_all(root.join("adapters")).unwrap();
        std::fs::write(root.join("adapters/acme.py"), "acme = adapter()\n").unwrap();
        let mut project = Project::find(&root).unwrap();
        let mut host = grida_fx_core::host::FakeHost::new().with_adapter(
            "adapters/acme.py#acme",
            Ok(grida_fx_protocol::AdapterLoadResult {
                adapter: grida_fx_protocol::AdapterDeclaration {
                    version: Some(1),
                    capabilities: [
                        ("image.generate".to_string(), CallKind::Request),
                        ("video.generate".to_string(), CallKind::Job),
                    ]
                    .into_iter()
                    .collect(),
                },
                closure: vec![grida_fx_protocol::ClosureEntry {
                    label: "adapters/acme.py".into(),
                    path: root.join("adapters/acme.py").to_string_lossy().into_owned(),
                }],
            }),
        );
        let (lines, failed) = adapter_lines(&mut project, &mut host);
        assert_eq!(
            lines,
            [
                "adapter   acme adapters/acme.py#acme version 1: image.generate (request), \
                 video.generate (job)",
                "adapter   bad adapters/missing.py#bad cannot load: no file adapters/missing.py",
            ]
        );
        assert!(failed);
        // Its routes are completed and served by it; one of a capability it does not declare,
        // by none.
        let text = "fx: routes/v1\nroutes:\n  - { capability: image.generate, route: img-a@acme, \
                    price: { cap_usd: 0.1 } }\n  - { capability: structured.generate, route: \
                    text-a@acme, price: { cap_usd: 0.1 } }\n";
        let document = grida_fx_core::yaml::load(text.as_bytes(), "routes.yaml").unwrap();
        let declarations = project.declarations();
        let catalog =
            RouteTable::from_document_over(&document, "routes.yaml", &[], &declarations).unwrap();
        let without = Keys::from_environment(&Environment::declared(&[], &declarations));
        assert_eq!(
            route_lines(&catalog, &without, &[]),
            [
                "route     image.generate img-a@acme no key (ACME_API_KEY)",
                "route     structured.generate text-a@acme no adapter",
            ]
        );
        let with = Keys::from_environment(&Environment::declared(
            &[("ACME_API_KEY", "acme-made-up-value")],
            &declarations,
        ));
        assert_eq!(
            route_lines(&catalog, &with, &[])[0],
            "route     image.generate img-a@acme servable"
        );
        // A project without adapters asks no host.
        let mut plain = Project::find(folder.path().join("adapters").as_path()).unwrap();
        plain.document.providers.clear();
        let mut unasked = grida_fx_core::host::FakeHost::new();
        assert_eq!(adapter_lines(&mut plain, &mut unasked), (Vec::new(), false));
        assert_eq!(unasked.adapter_calls, 0);
    }

    /// A table of `(capability, route)` pairs, priced alike.
    fn table(routes: &[(&str, &str)]) -> RouteTable {
        let entries: Vec<String> = routes
            .iter()
            .map(|(capability, route)| {
                format!(
                    "  - {{ capability: {capability}, route: {route}, price: {{ low_usd: 0.01, \
                     high_usd: 0.02 }} }}\n"
                )
            })
            .collect();
        let text = format!("fx: routes/v1\nroutes:\n{}", entries.concat());
        let document = grida_fx_core::yaml::load(text.as_bytes(), "routes.yaml").unwrap();
        RouteTable::from_document(&document, "routes.yaml").unwrap()
    }

    #[test]
    fn route_lines_say_whether_a_live_run_could_serve_each_route() {
        let catalog = table(&[
            (
                "video.generate",
                "google/gemini-omni-flash/v1.1/image-to-video@fal",
            ),
            ("image.generate", "img-a@acme"),
            ("image.generate", "gpt-image-2.5-sunburst@openai"),
            ("background.remove", "bg@fal"),
            ("vision.review", "judge@openrouter"),
        ]);
        let value = "fx-made-up-fal-value-41d7";
        let keys = Keys::from_pairs(&[(KeyName::Fal, value)]);
        let lines = route_lines(&catalog, &keys, &[]);
        assert_eq!(
            lines,
            [
                "route     background.remove bg@fal servable",
                "route     image.generate gpt-image-2.5-sunburst@openai no key (OPENAI_API_KEY)",
                "route     image.generate img-a@acme no adapter",
                "route     video.generate google/gemini-omni-flash/v1.1/image-to-video@fal \
                 servable",
                "route     vision.review judge@openrouter no adapter",
            ]
        );
        assert!(lines.iter().all(|line| !line.contains(value)));
    }

    #[test]
    fn route_lines_judge_a_route_by_the_adapter_its_contract_names() {
        // Made-up models on providers FX speaks are served by their pairs' defaults; a contract
        // naming an adapter FX does not have is served by none.
        let entries = [
            "{ capability: image.generate, route: acme/img-a@openrouter, price: { cap_usd: 0.5 } }",
            "{ capability: image.edit, route: acme/img-a/edit@fal, price: { cap_usd: 0.5 } }",
            "{ capability: image.edit, route: acme/img-a@gg, price: { cap_usd: 0.5 } }",
            "{ capability: image.generate, route: acme/img-b@openrouter, price: { usd: 0.1 }, \
             contract: { adapter: fx-openrouter-image-v1 } }",
            "{ capability: image.generate, route: acme/img-c@openrouter, price: { usd: 0.1 }, \
             contract: { adapter: acme-x } }",
        ];
        let text = format!("fx: routes/v1\nroutes:\n  - {}\n", entries.join("\n  - "));
        let document = grida_fx_core::yaml::load(text.as_bytes(), "routes.yaml").unwrap();
        let catalog = RouteTable::from_document(&document, "routes.yaml").unwrap();
        let keys = Keys::from_pairs(&[
            (KeyName::OpenRouter, "fx-made-up-or-value"),
            (KeyName::Fal, "fx-made-up-fal-value"),
            (KeyName::GridaGateway, "fx-made-up-gg-value"),
        ]);
        assert_eq!(
            route_lines(&catalog, &keys, &[]),
            [
                "route     image.edit acme/img-a/edit@fal servable",
                "route     image.edit acme/img-a@gg servable",
                "route     image.generate acme/img-a@openrouter servable",
                "route     image.generate acme/img-b@openrouter servable",
                "route     image.generate acme/img-c@openrouter no adapter",
            ]
        );
    }

    /// Codex found on `PATH` naming `version`, and no Grok Build.
    fn installed(version: Version) -> Vec<Installed> {
        let program = grida_fx_providers::installed::Program {
            path: "/opt/acme/bin/codex".into(),
            origin: "PATH",
        };
        vec![
            Installed {
                name: "codex",
                program: Some(program),
                version: Some(version),
            },
            Installed {
                name: "grok",
                program: None,
                version: None,
            },
        ]
    }

    #[test]
    fn program_lines_say_where_each_program_was_found_and_its_version() {
        let older = Version::Older {
            version: "0.150.0".into(),
            minimum: "0.160.1",
        };
        assert_eq!(
            program_lines(&installed(older)),
            [
                "program   codex /opt/acme/bin/codex (PATH, 0.150.0)",
                "program   grok not installed",
            ]
        );
        let mut found = installed(Version::Unnamed);
        assert_eq!(
            program_lines(&found)[0],
            "program   codex /opt/acme/bin/codex (PATH, no version)"
        );
        // A program asked nothing before it starts shows none.
        found[0].version = None;
        assert_eq!(
            program_lines(&found)[0],
            "program   codex /opt/acme/bin/codex (PATH)"
        );
    }

    #[test]
    fn every_built_in_route_has_a_line() {
        let catalog = crate::engine::builtin_routes().unwrap();
        let supported = installed(Version::Supported("0.160.1".into()));
        let lines = route_lines(&catalog, &Keys::none(), &supported);
        assert_eq!(lines.len(), catalog.entries.len());
        // The Codex and Grok Build routes need no key: they need the program, and Codex one
        // that is recent enough.
        let (grok, lines_but_grok): (Vec<&String>, Vec<&String>) =
            lines.iter().partition(|line| line.contains("@grok "));
        let (codex, keyed): (Vec<&String>, Vec<&String>) = lines_but_grok
            .into_iter()
            .partition(|line| line.contains("@codex "));
        assert_eq!(grok.len(), 2, "image.edit and image.generate");
        for line in grok {
            assert!(
                line.ends_with("imagine@grok not installed (grok)"),
                "{line}"
            );
        }
        assert!(
            keyed.iter().all(|line| line.contains(" no key (")),
            "{lines:#?}"
        );
        assert_eq!(codex.len(), 2, "image.edit and image.generate");
        for line in codex {
            assert!(line.ends_with("imagegen@codex servable"), "{line}");
        }
        let older = Version::Older {
            version: "0.150.0".into(),
            minimum: "0.160.1",
        };
        for (version, state) in [
            (older, "too old (codex 0.150.0; FX needs 0.160.1+)"),
            (Version::Unnamed, "no version (codex)"),
        ] {
            let lines = route_lines(&catalog, &Keys::none(), &installed(version));
            assert!(
                lines.contains(&format!("route     image.edit imagegen@codex {state}")),
                "{lines:#?}"
            );
        }
        let mut sorted = lines.clone();
        sorted.sort();
        assert_eq!(sorted, lines, "sorted by capability, then id");
        assert!(
            lines.contains(
                &"route     image.generate gpt-image-2.5-sunburst@openai no key (OPENAI_API_KEY)"
                    .to_string()
            )
        );
    }

    #[test]
    fn uses_lines_count_steps_and_say_whether_a_live_run_could_serve_each_route() {
        let catalog = table(&[
            ("background.remove", "bg@fal"),
            ("image.generate", "gpt-image-2.5-sunburst@openai"),
        ]);
        let keys = Keys::from_pairs(&[(KeyName::Fal, "fx-made-up-fal-value-41d7")]);
        let used = |routes: &[(&str, Option<&str>, usize)]| -> UsedRoutes {
            routes
                .iter()
                .map(|(capability, route, count)| {
                    (
                        (
                            capability.to_string(),
                            route.map(|route| RouteSelection {
                                selector: route.to_string(),
                                provider: None,
                                source: grida_fx_core::routes::RoutingSource::Step,
                                provider_source: None,
                            }),
                        ),
                        *count,
                    )
                })
                .collect()
        };
        let (lines, unservable) = uses_lines(
            &used(&[
                ("background.remove", Some("bg@fal"), 2),
                ("image.generate", Some("gpt-image-2.5-sunburst@openai"), 1),
                ("image.generate", None, 3),
                ("image.generate", Some("nope@acme"), 1),
            ]),
            &catalog,
            &keys,
            &[],
        );
        assert_eq!(
            lines,
            [
                "uses      background.remove bg@fal servable (2 steps)",
                "uses      image.generate no route (3 steps)",
                "uses      image.generate gpt-image-2.5-sunburst@openai no key (OPENAI_API_KEY) \
                 (1 step)",
                "uses      image.generate nope@acme not in the catalog (1 step)",
            ]
        );
        assert!(unservable);
        let (lines, unservable) = uses_lines(
            &used(&[("background.remove", Some("bg@fal"), 1)]),
            &catalog,
            &keys,
            &[],
        );
        assert_eq!(
            lines,
            ["uses      background.remove bg@fal servable (1 step)"]
        );
        assert!(!unservable);
        assert_eq!(
            uses_lines(&used(&[]), &catalog, &keys, &[]),
            (Vec::new(), false)
        );
    }

    #[test]
    fn model_choices_report_the_bound_route_and_configuration_sources() {
        use grida_fx_core::routes::RoutingSource;
        let mut catalog = table(&[("image.generate", "native-a@openai")]);
        catalog.entries[0].model_id = Some("org/img-a".into());
        let selection = RouteSelection {
            selector: "org/img-a".into(),
            provider: Some("openai".into()),
            source: RoutingSource::Step,
            provider_source: Some(RoutingSource::PlanningProject),
        };
        let used = BTreeMap::from([(("image.generate".into(), Some(selection.clone())), 2)]);
        let (lines, unavailable) = uses_lines(&used, &catalog, &Keys::from_pairs(&[]), &[]);
        assert!(unavailable);
        assert_eq!(
            lines,
            [
                "uses      image.generate native-a@openai no key (OPENAI_API_KEY) [model org/img-a from step; provider openai from planning_project] (2 steps)"
            ]
        );
        let missing = RouteSelection {
            provider: None,
            provider_source: None,
            ..selection.clone()
        };
        let (lines, unavailable) = uses_lines(
            &BTreeMap::from([(("image.generate".into(), Some(missing)), 1)]),
            &catalog,
            &Keys::from_pairs(&[]),
            &[],
        );
        assert!(unavailable);
        assert!(lines[0].contains("provider_preferences.image.generate"));
        // An unrelated configured key cannot select a different route.
        let keys = Keys::from_pairs(&[(KeyName::OpenRouter, "fx-made-up-openrouter-value")]);
        assert_eq!(
            uses_lines(&used, &catalog, &keys, &[]).0,
            uses_lines(&used, &catalog, &Keys::from_pairs(&[]), &[]).0
        );
    }

    #[test]
    fn qualified_routes_count_together_across_configuration_sources() {
        let mut registry = Registry::new(
            ".".into(),
            Vec::new(),
            Default::default(),
            IndexMap::from([("background.remove".into(), "bg@fal".into())]),
        );
        let default = step(Some("fx/background.remove@1"), None);
        let mut explicit = (*default).clone();
        explicit.route = Some("bg@fal".into());
        let mut used = UsedRoutes::new();
        count_route(&mut used, &default, &registry, "background.remove", 1);
        count_route(&mut used, &explicit, &registry, "background.remove", 1);
        let (lines, unavailable) = uses_lines(
            &used,
            &table(&[("background.remove", "bg@fal")]),
            &Keys::from_pairs(&[(KeyName::Fal, "fx-made-up-fal-value")]),
            &[],
        );
        assert!(!unavailable);
        assert_eq!(
            lines,
            ["uses      background.remove bg@fal servable (2 steps)"]
        );

        // Bare choices retain origins because doctor actually displays that distinction.
        registry
            .route_defaults
            .insert("background.remove".into(), "bg".into());
        registry
            .provider_preferences
            .insert("background.remove".into(), "fal".into());
        explicit.route = Some("bg".into());
        let mut used = UsedRoutes::new();
        count_route(&mut used, &default, &registry, "background.remove", 1);
        count_route(&mut used, &explicit, &registry, "background.remove", 1);
        assert_eq!(used.len(), 2);
    }

    #[test]
    fn an_interpreter_that_cannot_host_says_why() {
        let answered = |version, ready| Probe::Answered { version, ready };
        assert_eq!(
            unhostable(Language::Python, &answered((3, 9, 6), true)).as_deref(),
            Some("too old (3.9.6; FX needs 3.11+)")
        );
        // Too old wins over no grida: installing grida would not help.
        assert_eq!(
            unhostable(Language::Python, &answered((3, 9, 6), false)).as_deref(),
            Some("too old (3.9.6; FX needs 3.11+)")
        );
        assert_eq!(
            unhostable(Language::Python, &answered((3, 12, 4), false)).as_deref(),
            Some("no grida")
        );
        assert_eq!(
            unhostable(Language::Python, &Probe::Missing).as_deref(),
            Some("NOT FOUND")
        );
        assert_eq!(
            unhostable(Language::Python, &answered((3, 11, 0), true)),
            None
        );
        assert_eq!(unhostable(Language::Python, &Probe::Unknown), None);
    }

    #[test]
    fn a_node_that_cannot_host_says_why() {
        let answered = |version, ready| Probe::Answered { version, ready };
        assert_eq!(
            unhostable(Language::TypeScript, &answered((22, 12, 0), true)).as_deref(),
            Some("too old (22.12.0; FX needs 24+)")
        );
        assert_eq!(
            unhostable(Language::TypeScript, &answered((20, 1, 0), false)).as_deref(),
            Some("too old (20.1.0; FX needs 24+)")
        );
        assert_eq!(
            unhostable(Language::TypeScript, &answered((24, 3, 0), false)).as_deref(),
            Some("not Node.js 24+")
        );
        assert_eq!(
            unhostable(Language::TypeScript, &Probe::Missing).as_deref(),
            Some("NOT FOUND")
        );
        assert_eq!(
            unhostable(Language::TypeScript, &answered((24, 0, 0), true)),
            None
        );
        assert_eq!(unhostable(Language::TypeScript, &Probe::Unknown), None);
    }

    #[test]
    fn a_refused_key_file_is_named_once() {
        assert_eq!(
            dotenv_refusal(".env contains duplicate key: FAL_KEY"),
            "keys      .env contains duplicate key: FAL_KEY"
        );
        assert_eq!(
            dotenv_refusal("cannot be read"),
            "keys      .env: cannot be read"
        );
    }

    #[test]
    fn without_the_key_file_the_process_environment_still_counts() {
        let values = [
            ("FAL_KEY", " fal-made-up "),
            ("TRIPO_API_KEY", "  "),
            ("HOME", "/nowhere"),
            ("OPENAI_BASE_URL", "https://proxy.example.test/v1"),
        ];
        let env = |name: &str| {
            values
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        };
        let environment = process_environment(&env, &Declarations::built_in());
        assert_eq!(environment.get("FAL_KEY"), Some("fal-made-up"));
        assert_eq!(environment.source("FAL_KEY"), Some(KeySource::Environment));
        assert_eq!(environment.get("TRIPO_API_KEY"), None);
        assert_eq!(environment.get("HOME"), None);
        assert_eq!(
            environment.get("OPENAI_BASE_URL"),
            Some("https://proxy.example.test/v1")
        );
    }

    #[test]
    fn built_ins_are_recognised() {
        assert!(is_builtin("fx/image.generate@1"));
        assert!(is_builtin("fx/select@12"));
        assert!(is_builtin("fx/nosuch@1"));
        assert!(!is_builtin("fx/image.generate"));
        assert!(!is_builtin("fx/Image@1"));
        assert!(!is_builtin("fx/image..x@1"));
        assert!(!is_builtin("fx/@1"));
        assert!(!is_builtin("fx/x@"));
        assert!(!is_builtin("./nodes/x.py#fx"));
        assert!(!is_builtin("acme/pack.x@1"));
    }
}
