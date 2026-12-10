//! The `grida-fx` command.

mod args;
#[cfg(unix)]
mod attached;
mod cli;
mod engine;
mod interrupt;
mod invoker;
mod models;
mod print;
mod verbs;

fn main() -> std::process::ExitCode {
    cli::main(std::env::args_os().collect())
}
