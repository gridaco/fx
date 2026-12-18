//! The `grida-fx` command.

mod args;
#[cfg(unix)]
mod attached;
mod cli;
mod engine;
#[cfg(unix)]
mod host_exchange;
mod interrupt;
mod invoker;
mod models;
#[cfg(unix)]
mod node_relay;
mod print;
#[cfg(unix)]
mod supervised;
mod verbs;

fn main() -> std::process::ExitCode {
    let args: Vec<_> = std::env::args_os().collect();
    #[cfg(unix)]
    {
        if let Some(code) = node_relay::entry(&args).or_else(|| supervised::entry(&args)) {
            return code;
        }
        if let Some(stage) = std::env::var_os(node_relay::STAGE)
            && let Err(error) = grida_fx_core::project_access::restrict(
                stage.into(),
                std::env::var_os(node_relay::PROJECT).map(Into::into),
            )
        {
            eprintln!("grida-fx: cannot bind the hosted project ({error})");
            return std::process::ExitCode::from(2);
        }
        if let Err(error) = node_relay::initialize() {
            eprintln!("grida-fx: {}", error.message);
            return std::process::ExitCode::from(2);
        }
    }
    cli::main(args)
}
