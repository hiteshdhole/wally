//! wally: wallpaper engine, CLI and picker for MangoWM and other wlroots compositors.
mod config;
mod engine;
#[cfg(feature = "gui")]
mod gui;
mod ipc;
mod render;

use anyhow::Result;
use clap::{Parser, Subcommand};
use ipc::Request;
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "wally", version, about = "Wallpaper engine and picker for MangoWM and other wlroots compositors")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the wallpaper daemon (put this in your compositor autostart)
    Daemon,
    /// Open the graphical picker and settings window
    Pick,
    /// Set a specific wallpaper
    Set {
        path: PathBuf,
        /// Only this monitor (see `wally outputs`)
        #[arg(short, long)]
        output: Option<String>,
    },
    /// Next wallpaper in your folder
    Next {
        #[arg(short, long)]
        output: Option<String>,
    },
    /// Previous wallpaper in your folder
    Prev {
        #[arg(short, long)]
        output: Option<String>,
    },
    /// A random wallpaper
    Random {
        #[arg(short, long)]
        output: Option<String>,
    },
    /// Print the current wallpaper
    Current,
    /// List monitors
    Outputs,
    /// Re-read the config file
    Reload,
    /// Stop the daemon
    Quit,
}

fn client(req: Request) -> Result<()> {
    let resp = ipc::send(&req)?;
    if !resp.ok {
        eprintln!("wally: {}", resp.msg);
        std::process::exit(1);
    }
    if !resp.msg.is_empty() {
        println!("{}", resp.msg);
    }
    Ok(())
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Daemon => engine::run(),
        Cmd::Pick => {
            #[cfg(feature = "gui")]
            {
                gui::run()
            }
            #[cfg(not(feature = "gui"))]
            {
                anyhow::bail!("this build has no GUI; rebuild with the `gui` feature")
            }
        }
        Cmd::Set { path, output } => {
            // resolve relative paths here: the daemon runs somewhere else
            let abs = std::fs::canonicalize(&path).unwrap_or(path);
            client(Request::Set { path: abs.to_string_lossy().into_owned(), output })
        }
        Cmd::Next { output } => client(Request::Next { output }),
        Cmd::Prev { output } => client(Request::Prev { output }),
        Cmd::Random { output } => client(Request::Random { output }),
        Cmd::Current => client(Request::Current),
        Cmd::Outputs => client(Request::Outputs),
        Cmd::Reload => client(Request::Reload),
        Cmd::Quit => client(Request::Quit),
    }
}
