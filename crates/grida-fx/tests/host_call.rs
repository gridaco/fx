//! One-shot host calls against a synthetic adapter over the local host binding.
#![cfg(unix)]

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use grida_fx_protocol::framing::{read_message, write_message};
use grida_fx_providers::testing::media;
use serde_json::{Value, json};
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(10);
const SCOPE: &str = "11111111111111111111111111111111";
const REQUEST_ID: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const PROMPT: &str = "Draw a lantern\n${{ inputs.literal }}";
const CAPABILITY: &str = "image.generate";
const ROUTE: &str = "img-a@acme";

struct HostDir {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl HostDir {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
        Self { _dir: dir, root }
    }

    fn listen(&self) -> UnixListener {
        let socket = self.root.join("adapter.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        fs::set_permissions(socket, fs::Permissions::from_mode(0o600)).unwrap();
        listener.set_nonblocking(true).unwrap();
        listener
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_grida-fx"));
        command
            .args(args)
            .current_dir(&self.root)
            .env_clear()
            .env("GRIDA_FX_NETWORK", "off")
            .env("NO_COLOR", "1");
        command
    }

    fn request(&self, request: Value) -> Process {
        Process::start(self.command(&["call-host"]), request)
    }

    fn result(&self, request: Value, exit: i32) -> Value {
        let mut child = self.request(request);
        let result = child.read();
        child.finish(exit);
        result
    }
}

struct Process {
    child: Child,
    replies: Receiver<Result<String, io::Error>>,
}

impl Process {
    fn start(mut command: Command, request: Value) -> Self {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        serde_json::to_writer(&mut stdin, &request).unwrap();
        drop(stdin);
        let stdout = child.stdout.take().unwrap();
        let (sender, replies) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        Self { child, replies }
    }

    fn read(&self) -> Value {
        let reply = self.replies.recv_timeout(TIMEOUT).unwrap().unwrap();
        serde_json::from_str(&reply).unwrap_or_else(|error| panic!("{error}: {reply}"))
    }

    fn finish(&mut self, exit: i32) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert_eq!(status.code(), Some(exit), "{:?}", self.replies.try_recv());
                return;
            }
            assert!(Instant::now() < deadline, "FX did not exit");
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Adapter {
    socket: BufReader<UnixStream>,
}

impl Adapter {
    fn accept(listener: &UnixListener, process: &mut Process) -> Self {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            match listener.accept() {
                Ok((socket, _)) => {
                    socket.set_nonblocking(false).unwrap();
                    socket.set_read_timeout(Some(TIMEOUT)).unwrap();
                    socket.set_write_timeout(Some(TIMEOUT)).unwrap();
                    return Self {
                        socket: BufReader::new(socket),
                    };
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    if let Some(status) = process.child.try_wait().unwrap() {
                        panic!(
                            "FX exited before opening the adapter: {status}; {:?}",
                            process.replies.try_recv()
                        );
                    }
                    assert!(Instant::now() < deadline, "FX did not call the adapter");
                    thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("adapter connection: {error}"),
            }
        }
    }

    fn read(&mut self) -> Value {
        let bytes = read_message(&mut self.socket).unwrap().unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    fn expect(&mut self, method: &str) -> Value {
        let message = self.read();
        assert_eq!(message["method"], method, "{message}");
        message
    }

    fn reply(&mut self, request: &Value, result: Value) {
        let message = json!({"jsonrpc": "2.0", "id": request["id"], "result": result});
        write_message(
            self.socket.get_mut(),
            &serde_json::to_vec(&message).unwrap(),
        )
        .unwrap();
    }

    fn load(&mut self) {
        let load = self.expect("adapter.load");
        assert_eq!(
            load["params"],
            json!({"path": "host", "attribute": "adapter"})
        );
        self.reply(
            &load,
            json!({
                "adapter": {"version": 1, "capabilities": {"image.generate": "request"}},
                "closure": []
            }),
        );
    }

    fn shutdown(&mut self) {
        let shutdown = self.expect("shutdown");
        self.reply(&shutdown, Value::Null);
        self.expect("exit");
    }
}

fn call() -> Value {
    json!({
        "prompt": PROMPT,
        "route": {
            "capability": "image.generate",
            "route": ROUTE,
            "price": {"low_usd": 0.01, "high_usd": 0.02}
        },
        "adapter_version": 1
    })
}

fn prepare_request() -> Value {
    json!({"kind": "prepare", "authority": SCOPE, "call": call()})
}

fn prepare(host: &HostDir, listener: &UnixListener) -> Value {
    prepare_with_request(host, listener, prepare_request())
}

fn prepare_with_request(host: &HostDir, listener: &UnixListener, request: Value) -> Value {
    let mut process = host.request(request);
    let mut adapter = Adapter::accept(listener, &mut process);
    adapter.load();
    // There is only a metadata exchange. An adapter.send here fails the assertion in shutdown.
    adapter.shutdown();
    let result = process.read();
    assert_eq!(result["kind"], "fx-host-call-result-v1", "{result}");
    assert_eq!(result["status"], "planned", "{result}");
    process.finish(0);
    assert_eq!(result["route"], ROUTE);
    assert!(result["plan_id"].is_string(), "{result}");
    assert!(result["run"].is_null(), "{result}");
    assert!(!host.root.join(".fx").exists());
    result
}

fn start(prepared: &Value) -> Value {
    json!({
        "kind": "start",
        "authority": SCOPE,
        "call": call(),
        "request_id": REQUEST_ID,
        "plan_id": prepared["plan_id"],
        "max_usd": "0.10"
    })
}

fn status() -> Value {
    json!({"kind": "status", "authority": SCOPE, "request_id": REQUEST_ID})
}

fn assert_no_connection(listener: &UnixListener) {
    assert!(
        listener
            .accept()
            .is_err_and(|error| error.kind() == io::ErrorKind::WouldBlock),
        "FX opened another provider connection"
    );
}

#[test]
fn a_malformed_forecast_is_refused_before_connecting_to_the_adapter() {
    let host = HostDir::new();
    let listener = host.listen();
    for price in [
        json!({"low_usd": 0.02, "high_usd": 0.01}),
        json!({"usd": 0.1 + 0.2}),
        json!({"usd": "private-input"}),
    ] {
        let mut request = prepare_request();
        request["call"]["route"]["price"] = price;
        let result = host.result(request, 1);
        assert_eq!(result["error"]["code"], "invalid_forecast", "{result}");
        assert!(!result.to_string().contains("private-input"), "{result}");
    }
    let mut request = prepare_request();
    request["call"]["route"]["features"] = json!("not an array");
    let result = host.result(request, 1);
    assert_eq!(result["error"]["code"], "unsupported_route", "{result}");
    assert_no_connection(&listener);
}

#[test]
fn built_in_prepare_uses_static_route_and_only_the_explicit_selected_key() {
    let host = HostDir::new();
    let route = "openai/gpt-image-2.5-sunburst@openrouter";
    let store = host.root.join(".grida/providers");
    fs::create_dir_all(&store).unwrap();
    fs::set_permissions(&store, fs::Permissions::from_mode(0o700)).unwrap();
    let credentials = store.join("credentials.toml");
    fs::write(
        &credentials,
        "version = 1\n[migration]\nstate = 'unstarted'\nremoved = []\n\
        [providers.openrouter]\napi_key = 'synthetic-saved-key'\n",
    )
    .unwrap();
    fs::set_permissions(credentials, fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(
        host.root.join(".env"),
        "OPENROUTER_API_KEY=synthetic-local-key\n",
    )
    .unwrap();
    let call = json!({"route": route, "prompt": PROMPT, "size": "1024x1024"});
    let prepare = json!({"kind": "prepare", "authority": SCOPE, "call": call});
    let mut command = host.command(&["call-host"]);
    command
        .env("GRIDA_HOME", host.root.join(".grida"))
        .env("OPENAI_API_KEY", "synthetic-unselected-key")
        .env("OPENROUTER_BASE_URL", "not a URL");
    let mut process = Process::start(command, prepare.clone());
    let missing = process.read();
    process.finish(1);
    assert_eq!(missing["error"]["code"], "setup_required", "{missing}");
    assert_eq!(missing["setup"], "required", "{missing}");
    assert_eq!(missing["route"], route);

    let with_key = || {
        let mut command = host.command(&["call-host"]);
        command.env("OPENROUTER_API_KEY", "synthetic-selected-key");
        command
    };
    let mut process = Process::start(with_key(), prepare);
    let prepared = process.read();
    process.finish(0);
    assert_eq!(prepared["setup"], "configured", "{prepared}");
    assert_eq!(prepared["plan_id"], missing["plan_id"]);
    assert_eq!(prepared["forecast"], missing["forecast"]);
    let ordinary = host
        .command(&[
            "call",
            CAPABILITY,
            "--route",
            route,
            "--prompt",
            PROMPT,
            "--size",
            "1024x1024",
            "--dry-run",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(ordinary.status.success(), "{ordinary:?}");
    let ordinary: Value = serde_json::from_slice(&ordinary.stdout).unwrap();
    assert_eq!(prepared["forecast"], ordinary["forecast"]);
    let request = json!({
        "kind": "start", "authority": SCOPE, "call": call, "request_id": REQUEST_ID,
        "plan_id": prepared["plan_id"], "max_usd": "2"
    });
    let absent = host.result(request.clone(), 1);
    assert_eq!(absent["error"]["code"], "setup_required", "{absent}");
    let mut process = Process::start(with_key(), request);
    let offline = process.read();
    process.finish(1);
    assert_eq!(
        offline["error"]["code"], "execution_unavailable",
        "{offline}"
    );
    assert!(!host.root.join(".fx").exists());
}

#[test]
fn accepted_call_recovers_its_original_image_after_a_lost_reply() {
    let host = HostDir::new();
    // An ambient project must not change this host-selected route or load project code.
    fs::write(host.root.join("fx.yaml"), "not an FX project").unwrap();
    let missing = host.result(prepare_request(), 1);
    assert_eq!(missing["setup"], "required", "{missing}");
    assert!(missing["plan_id"].is_string(), "{missing}");
    let listener = host.listen();
    let prepared = prepare(&host, &listener);
    assert_eq!(prepared["forecast"]["low_usd"], 0.01);
    assert_eq!(prepared["forecast"]["high_usd"], 0.02);

    let start = start(&prepared);
    let mut low_ceiling = start.clone();
    low_ceiling["max_usd"] = json!("0.001");
    let refused = host.result(low_ceiling, 1);
    assert_eq!(refused["error"]["code"], "budget_required", "{refused}");
    assert_no_connection(&listener);
    let mut process = host.request(start.clone());
    let mut adapter = Adapter::accept(&listener, &mut process);
    adapter.load();
    let send = adapter.expect("adapter.send");
    assert_eq!(send["params"]["route"]["id"], ROUTE, "{send}");
    assert_eq!(send["params"]["request"]["prompt"], PROMPT, "{send}");
    assert_eq!(send["params"]["attempt"], 1, "{send}");

    // A separate process can see the accepted invocation while the send is waiting for a reply.
    let accepted = process.read();
    assert_eq!(accepted["kind"], "fx-host-call-accepted-v1", "{accepted}");
    assert_eq!(accepted["request_id"], REQUEST_ID, "{accepted}");
    assert!(accepted["invocation_id"].is_string(), "{accepted}");
    let in_progress = host.result(status(), 1);
    assert_eq!(
        in_progress["invocation_id"], accepted["invocation_id"],
        "{in_progress}"
    );
    assert_eq!(in_progress["run"], accepted["run"], "{in_progress}");
    let duplicate = host.result(start.clone(), 1);
    assert_eq!(
        duplicate["invocation_id"], accepted["invocation_id"],
        "{duplicate}"
    );
    assert_no_connection(&listener);

    let image = media::png(2, 2, None);
    adapter.reply(
        &send,
        json!({"outcome": "answered", "cost_usd": 0.01, "data": null,
               "files": {"image": {"kind": "image/png", "base64": STANDARD.encode(&image)}}}),
    );
    adapter.shutdown();
    process.finish(0);
    // The caller deliberately loses the final reply and opens a new FX process to recover it.
    drop(process);

    // A later invocation in the FX event log cannot change which result this host request owns.
    let log = host
        .root
        .join(accepted["run"].as_str().unwrap())
        .join("events.jsonl");
    let events = fs::read_to_string(&log).unwrap();
    let mut later: Value = serde_json::from_str(events.lines().last().unwrap()).unwrap();
    assert_eq!(later["event"], "run_finished");
    later["invocation_id"] = json!("22222222222222222222222222222222");
    later["charged_usd"] = json!(0.09);
    writeln!(
        fs::OpenOptions::new().append(true).open(log).unwrap(),
        "{later}"
    )
    .unwrap();

    let recovered = host.result(status(), 0);
    let repeated = host.result(start.clone(), 0);
    for result in [recovered, repeated] {
        assert_eq!(result["status"], "ok", "{result}");
        assert_eq!(
            result["invocation_id"], accepted["invocation_id"],
            "{result}"
        );
        assert_eq!(result["charged_usd"], 0.01, "{result}");
        let artifact = result["artifact"].as_str().unwrap();
        assert_eq!(fs::read(host.root.join(artifact)).unwrap(), image);
    }

    let mut changed_authority = start.clone();
    changed_authority["authority"] = json!("other-account");
    let refused = host.result(changed_authority, 1);
    assert_eq!(refused["status"], "refused", "{refused}");
    let mut wrong_lookup = status();
    wrong_lookup["authority"] = json!("other-account");
    let refused = host.result(wrong_lookup, 1);
    assert_eq!(refused["status"], "refused", "{refused}");
    assert!(refused["artifact"].is_null(), "{refused}");
    let mut changed_route = start;
    changed_route["call"]["route"]["route"] = json!("img-b@acme");
    let refused = host.result(changed_route, 1);
    assert_eq!(refused["status"], "refused", "{refused}");
    assert_no_connection(&listener);
}

#[test]
fn a_disconnected_adapter_leaves_the_original_call_uncertain_without_a_resend() {
    let host = HostDir::new();
    let socket_dir = HostDir::new();
    let listener = socket_dir.listen();
    let mut prepare = prepare_request();
    prepare["adapter_socket"] = json!(socket_dir.root.join("adapter.sock"));
    let prepared = prepare_with_request(&host, &listener, prepare);
    let mut request = start(&prepared);
    request["adapter_socket"] = json!(socket_dir.root.join("adapter.sock"));
    let mut process = host.request(request.clone());
    let mut adapter = Adapter::accept(&listener, &mut process);
    adapter.load();
    adapter.expect("adapter.send");
    let accepted = process.read();
    assert_eq!(accepted["kind"], "fx-host-call-accepted-v1", "{accepted}");
    // The exchange left FX. Breaking the adapter connection proves nothing about admission.
    drop(adapter);
    let outcome = process.read();
    process.finish(1);
    for result in [outcome, host.result(status(), 1), host.result(request, 1)] {
        assert_eq!(result["status"], "uncertain", "{result}");
        assert_eq!(
            result["invocation_id"], accepted["invocation_id"],
            "{result}"
        );
        assert!(result["artifact"].is_null(), "{result}");
    }
    assert_no_connection(&listener);
}

#[test]
fn cancellation_after_dispatch_preserves_the_settled_amount_on_lookup() {
    let host = HostDir::new();
    let listener = host.listen();
    let prepared = prepare(&host, &listener);
    let mut process = host.request(start(&prepared));
    let mut adapter = Adapter::accept(&listener, &mut process);
    adapter.load();
    adapter.expect("adapter.send");
    let accepted = process.read();
    let cancel = host
        .command(&[
            "cancel",
            accepted["run"].as_str().unwrap(),
            "--invocation",
            accepted["invocation_id"].as_str().unwrap(),
            "--json",
        ])
        .output()
        .unwrap();
    assert!(cancel.status.success(), "{cancel:?}");
    drop(adapter);

    let result = process.read();
    process.finish(1);
    for result in [result, host.result(status(), 1)] {
        assert_eq!(result["status"], "uncertain", "{result}");
        assert_eq!(result["charged_usd"], 0.02, "{result}");
        assert_eq!(
            result["invocation_id"], accepted["invocation_id"],
            "{result}"
        );
    }
    assert_no_connection(&listener);
}
