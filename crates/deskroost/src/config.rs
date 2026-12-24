//! `~/.config/deskroost/config.toml` and where things are kept.

use std::net::SocketAddr;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use deskroost_tmux::{TmuxSocket, TmuxTarget};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Present on the PC that browsers connect to.
    pub hub: Option<HubPart>,
    /// Present on every PC to show.
    pub agent: Option<AgentPart>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HubPart {
    /// Exact addresses typed in the browser, such as `https://pc.example.ts.net`.
    pub origins: Vec<String>,
    /// Extra port for a browser on this PC. Loopback only.
    pub tcp: Option<SocketAddr>,
    pub web_dir: Option<PathBuf>,
    /// `https://…` of another hub that sees the same PCs. This one then sends alerts only while the
    /// other cannot be reached.
    pub alerts_after: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPart {
    /// `https://…` of a hub on another PC. Left out when the hub is on this PC.
    pub hub: Option<String>,
    /// Hubs that show this PC as well: `https://…`, or the path of the socket of a hub on this PC.
    #[serde(default)]
    pub more_hubs: Vec<String>,
    /// tmux socket name, `default` for the ordinary server.
    pub tmux: String,
    /// More Claude config folders than the ones found in running chats.
    #[serde(default)]
    pub claude_profiles: Vec<PathBuf>,
}

impl AgentPart {
    pub fn tmux_target(&self) -> TmuxTarget {
        TmuxTarget {
            socket: TmuxSocket::Name(self.tmux.clone()),
            config: None,
        }
    }
}

impl Config {
    pub fn read(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("cannot read {}", path.display()))?;
        let cfg: Self = toml::from_str(&text).with_context(|| format!("in {}", path.display()))?;
        ensure!(
            cfg.hub.is_some() || cfg.agent.is_some(),
            "{} has neither [hub] nor [agent]",
            path.display()
        );
        Ok(cfg)
    }
}

pub struct Places {
    pub home: PathBuf,
    pub config: PathBuf,
    /// Databases and the agent key.
    pub data: PathBuf,
    /// Reports from Claude hooks.
    pub reports: PathBuf,
    /// Pictures on their way to a chat.
    pub pictures: PathBuf,
    runtime: Option<PathBuf>,
}

impl Places {
    pub fn find() -> Result<Self> {
        let dir = |name: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        };
        let home = dir("HOME").context("HOME is not set")?;
        let xdg = |name: &str, usual: &str| {
            dir(name)
                .unwrap_or_else(|| home.join(usual))
                .join("deskroost")
        };
        Ok(Self {
            config: xdg("XDG_CONFIG_HOME", ".config").join("config.toml"),
            data: xdg("XDG_DATA_HOME", ".local/share"),
            reports: xdg("XDG_STATE_HOME", ".local/state").join("reports"),
            pictures: xdg("XDG_CACHE_HOME", ".cache").join("pictures"),
            runtime: dir("XDG_RUNTIME_DIR"),
            home,
        })
    }

    pub fn socket(&self) -> Result<PathBuf> {
        let runtime = self.runtime.as_ref();
        Ok(runtime
            .context("XDG_RUNTIME_DIR is not set")?
            .join("deskroost/hub.sock"))
    }

    pub fn create(&self) -> Result<()> {
        private_dir(&self.data)?;
        private_dir(&self.reports)
    }
}

/// Creates it for this user only. An existing one must already be so.
pub fn private_dir(path: &Path) -> Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .with_context(|| format!("cannot create {}", path.display()))?;
    let mode = std::fs::metadata(path)?.mode();
    ensure!(
        mode & 0o077 == 0,
        "{} can be opened by other users, run: chmod 700 '{}'",
        path.display(),
        path.display()
    );
    Ok(())
}
