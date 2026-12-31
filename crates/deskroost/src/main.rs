//! DeskRoost: tmux windows, Claude chats and PC stats in a browser.

mod agent;
mod config;
mod git;
mod once;
mod sleep;
mod talk;

use std::io::{IsTerminal, Read, Write};
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};
use std::sync::Arc;

use agent::{AgentConfig, LocalPc, Seat};
use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand};
use config::{Config, HubPart, Places};
use deskroost_alerts::{Alerts, AlertsConfig};
use deskroost_claude::ClaudeConfig;
use deskroost_hub::link::{self, HttpsUrl, HubTarget, LinkConfig, LinkStatus};
use deskroost_hub::{Hub, HubConfig, TcpListen};
use deskroost_metrics::MetricsConfig;
use deskroost_proto::PcId;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::watch;
use tracing_subscriber::filter::LevelFilter;

#[derive(Parser)]
#[command(
    name = "deskroost",
    version,
    about = "DeskRoost: your PCs, terminals and Claude chats in a browser"
)]
struct Args {
    #[arg(long, global = true, value_name = "FILE")]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the parts named in the config file
    Serve,
    /// Show a new one-time code for the first password
    SetupCode,
    /// Forget the password, log everyone out and show a new one-time code
    ResetPassword,
    /// List PCs and those waiting for approval
    Pcs,
    /// Accept a PC by the code it shows
    Approve { code: String },
    /// Give a PC another name
    Rename { pc: String, name: String },
    /// Remove a PC
    Revoke { pc: String },
    /// Called by Claude Code hooks
    #[command(hide = true)]
    Hook,
    /// Called as the Claude Code status line; passes its input on to COMMAND
    #[command(hide = true)]
    Statusline {
        #[arg(last = true)]
        command: Vec<String>,
    },
}

fn main() -> ExitCode {
    let args = Args::parse();
    // Standard output belongs to the caller: Claude Code reads what hooks print. The level is fixed,
    // because the WebSocket library writes keys and terminal contents at the finest one.
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(std::io::stderr().is_terminal())
        .with_max_level(LevelFilter::INFO)
        .init();
    let done = match args.command {
        Cmd::Hook => {
            hook();
            return ExitCode::SUCCESS;
        }
        Cmd::Statusline { command } => return statusline(&command),
        command => run(command, args.config),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("deskroost: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn input() -> Vec<u8> {
    let mut all = Vec::new();
    // Whatever arrived is still worth passing on.
    if let Err(e) = std::io::stdin().take(8 << 20).read_to_end(&mut all) {
        tracing::warn!("cannot read standard input: {e}");
    }
    all
}

/// Never fails, so that DeskRoost cannot stop a chat.
fn hook() {
    match Places::find() {
        Ok(places) => {
            let pane = std::env::var("TMUX_PANE").ok();
            deskroost_claude::report::hook(&input(), pane.as_deref(), &places.reports);
        }
        Err(e) => tracing::warn!("{e:#}"),
    }
}

fn statusline(command: &[String]) -> ExitCode {
    let json = input();
    match Places::find() {
        Ok(places) => deskroost_claude::report::statusline(&json, &places.reports),
        Err(e) => tracing::warn!("{e:#}"),
    }
    let Some((program, args)) = command.split_first() else {
        return ExitCode::SUCCESS;
    };
    let shown = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            if let Some(mut pipe) = child.stdin.take() {
                // It may finish without reading everything.
                let _ = pipe.write_all(&json);
            }
            child.wait()
        });
    match shown {
        Ok(status) => ExitCode::from(status.code().and_then(|c| c.try_into().ok()).unwrap_or(1)),
        Err(e) => {
            eprintln!("deskroost: cannot run {program}: {e}");
            ExitCode::FAILURE
        }
    }
}

#[tokio::main]
async fn run(command: Cmd, config: Option<PathBuf>) -> Result<()> {
    let places = Places::find()?;
    let cfg = Config::read(config.as_deref().unwrap_or(&places.config))?;
    places.create()?;
    if let Cmd::Serve = command {
        return serve(cfg, places).await;
    }
    let hub = cfg
        .hub
        .as_ref()
        .context("the hub is on another PC, run this there")?;
    let hub = open_hub(hub, &places)?;
    match command {
        Cmd::SetupCode => show_code(&hub.new_setup_code().await?.code),
        Cmd::ResetPassword => show_code(&hub.reset_password().await?.code),
        Cmd::Pcs => {
            for pc in hub.pcs().await? {
                println!("{}  {}  {}", pc.id, pc.name, pc.os);
            }
            for pc in hub.pending_pcs().await? {
                println!("waiting: {}  {}  code {}", pc.name, pc.os, pc.code);
            }
        }
        Cmd::Approve { code } => println!("added {}", hub.approve_pc(&code).await?.name),
        Cmd::Rename { pc, name } => hub.rename_pc(&PcId(pc), &name).await?,
        Cmd::Revoke { pc } => hub.revoke_pc(&PcId(pc)).await?,
        Cmd::Serve | Cmd::Hook | Cmd::Statusline { .. } => {}
    }
    Ok(())
}

fn show_code(code: &str) {
    println!(
        "One-time code: {code}\nOpen DeskRoost in the browser and enter it to set your password."
    );
}

fn open_hub(part: &HubPart, places: &Places) -> Result<Hub> {
    Ok(Hub::open(HubConfig {
        socket: places.socket()?,
        tcp: part.tcp.map(TcpListen::loopback).transpose()?,
        public_origins: part.origins.clone(),
        db_path: places.data.join("hub.sqlite"),
        web_dir: part.web_dir.clone(),
    })?)
}

async fn serve(cfg: Config, places: Places) -> Result<()> {
    // First, so that a stop during the start is clean too.
    let mut term = signal(SignalKind::terminate())?;
    let mut int = signal(SignalKind::interrupt())?;
    let (stop, stopping) = watch::channel(false);
    let stopped = move || {
        let mut stopping = stopping.clone();
        async move {
            // An error means the sender is gone, which is the end as well.
            let _ = stopping.wait_for(|s| *s).await;
        }
    };
    let mut parts = tokio::task::JoinSet::new();

    let hub = match &cfg.hub {
        Some(part) => {
            let hub = open_hub(part, &places)?;
            // Before the agent starts: it must never talk to someone else's hub.
            let bound = hub.bind().await?;
            let pcs = Arc::new(hub.clone());
            let alerts = AlertsConfig {
                db_path: places.data.join("alerts.sqlite"),
                after: part.alerts_after.clone(),
            };
            let alerts = Alerts::start(alerts, pcs.clone()).await?;
            hub.add_routes(deskroost_files::routes(pcs).merge(alerts.routes()));
            if !hub.is_set_up().await? {
                tracing::warn!("no password yet, run: deskroost setup-code");
            }
            let until = stopped();
            parts.spawn(async move { bound.serve(until).await.context("the hub stopped") });
            Some(hub)
        }
        None => None,
    };

    if let Some(part) = &cfg.agent {
        let first = match (&part.hub, &hub) {
            (Some(url), _) => HubTarget::Https(HttpsUrl::parse(url)?),
            (None, Some(_)) => HubTarget::Socket(places.socket()?),
            (None, None) => bail!("[agent] needs `hub` when there is no [hub] on this PC"),
        };
        // Every hub gets a key of its own: whoever has a key can pose as this PC.
        let mut links = vec![(first, "agent.key".to_owned(), None)];
        for name in &part.more_hubs {
            let target = match name.starts_with('/') {
                true => HubTarget::Socket(name.into()),
                false => HubTarget::Https(HttpsUrl::parse(name)?),
            };
            links.push((target, key_name(name), Some(name.clone())));
        }
        let runs_hub = hub.is_some();
        let own_hub = hub.filter(|_| part.hub.is_none());
        let pc = LocalPc::start(AgentConfig {
            tmux: part.tmux_target(),
            claude: ClaudeConfig {
                home: places.home.clone(),
                extra_profiles: part.claude_profiles.clone(),
                state_dir: places.reports.clone(),
                db_path: places.data.join("claude.sqlite"),
            },
            metrics: MetricsConfig::new(places.data.join("metrics.sqlite")),
            runs_hub,
            home: places.home.clone(),
            data: places.data.clone(),
        })
        .await?;
        let alone = links.len() == 1 && !runs_hub;
        for (hub, key, name) in links {
            let (status, seen) = watch::channel(LinkStatus::Connecting);
            let own_hub = own_hub.clone().filter(|_| name.is_none());
            tokio::spawn(follow(seen, own_hub, name.clone()));
            let link = LinkConfig {
                hub,
                key_path: places.data.join(key),
                status: Some(status),
            };
            let (until, until_the_end) = (stopped(), stopped());
            let seat = Seat::new(pc.clone());
            parts.spawn(async move {
                match link::run(link, Arc::new(seat), until).await {
                    // Other PCs still need the hub, and other hubs this PC.
                    Err(e) if !alone => {
                        let name = name.as_deref().unwrap_or("the first hub");
                        tracing::error!("this PC is no longer shown in DeskRoost by {name}: {e}");
                        until_the_end.await;
                        Ok(())
                    }
                    ended => ended.context("the link to the hub ended"),
                }
            });
        }
    }

    let first = tokio::select! {
        _ = term.recv() => Ok(()),
        _ = int.recv() => Ok(()),
        ended = parts.join_next() => match ended {
            Some(Ok(Ok(()))) => Err(anyhow!("a part of DeskRoost ended by itself")),
            Some(Ok(Err(e))) => Err(e),
            Some(Err(e)) => Err(e.into()),
            None => Ok(()),
        },
    };
    let _ = stop.send(true);
    let rest = tokio::time::timeout(std::time::Duration::from_secs(8), async {
        while let Some(ended) = parts.join_next().await {
            match ended {
                Ok(Ok(())) => {}
                Ok(Err(e)) => tracing::warn!("while stopping: {e:#}"),
                Err(e) => tracing::warn!("while stopping: {e}"),
            }
        }
    });
    if rest.await.is_err() {
        tracing::warn!("some parts did not stop in time");
    }
    first
}

/// The file for the key to another hub, such as `agent-pc.example.ts.net.key`.
fn key_name(hub: &str) -> String {
    let hub = hub.strip_prefix("https://").unwrap_or(hub);
    let safe = |c: char| {
        if c.is_ascii_alphanumeric() || c == '.' {
            c
        } else {
            '-'
        }
    };
    let name: String = hub.trim_matches('/').chars().map(safe).collect();
    format!("agent-{name}.key")
}

/// Logs the state of the link, and lets this PC into the hub that runs in this very program.
async fn follow(mut seen: watch::Receiver<LinkStatus>, own_hub: Option<Hub>, name: Option<String>) {
    let name = name.map(|n| format!(" {n}")).unwrap_or_default();
    while seen.changed().await.is_ok() {
        let now = seen.borrow_and_update().clone();
        match (now, &own_hub) {
            (LinkStatus::Pending { code }, Some(hub)) => match hub.approve_pc(&code).await {
                Ok(_) => tracing::info!("this PC was added to its own hub"),
                Err(e) => tracing::error!("cannot add this PC: {e}"),
            },
            (LinkStatus::Pending { code }, None) => {
                tracing::warn!("waiting for approval, enter this code in DeskRoost{name}: {code}");
            }
            (LinkStatus::Online, _) => tracing::info!("connected to the hub{name}"),
            (LinkStatus::Offline { reason }, _) => tracing::warn!("no hub{name}: {reason}"),
            (LinkStatus::Connecting, _) => {}
        }
    }
}
