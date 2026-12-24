//! Lists sessions, windows and panes.

use std::collections::HashMap;

use deskroost_proto::{
    PaneId, TmuxPane, TmuxSession, TmuxSessionId, TmuxTree, TmuxWindow, WindowId,
};

use crate::wire::{id, quote};

/// Number of replies to [`command`].
pub const REPLIES: usize = 2;

const CLIENTS: &str = "C\t#{session_id}\t#{client_pid}\t#{window_id}\t#{client_activity}";

/// Free text comes last with tabs and newlines replaced, because programs choose it.
const PANES: &str = "P\t#{pid}\t#{start_time}\t#{session_id}\t#{session_activity}\t#{window_id}\t\
     #{window_index}\t#{window_active}\t#{window_width}\t#{window_height}\t#{pane_id}\t#{pane_pid}\t\
     #{pane_active}\t#{pane_left}\t#{pane_top}\t#{pane_width}\t#{pane_height}\t#{?#{@deskroost-size},ours,#{window-size}}\t\
     #{s/[\n\t]/ /:session_name}\t#{s/[\n\t]/ /:window_name}\t#{s/[\n\t]/ /:pane_current_command}\t\
     #{s/[\n\t]/ /:pane_title}\t#{s/[\n\t]/ /:pane_current_path}";

pub fn command() -> String {
    format!(
        "list-clients -F {} ; list-panes -a -F {}",
        quote(CLIENTS.as_bytes()),
        quote(PANES.as_bytes())
    )
}

/// The same for a separate `tmux` process.
pub fn args() -> [&'static str; 8] {
    [
        "list-clients",
        "-F",
        CLIENTS,
        ";",
        "list-panes",
        "-a",
        "-F",
        PANES,
    ]
}

#[derive(Default, Debug)]
pub struct Listing {
    pub tree: TmuxTree,
    pub sessions: Vec<Session>,
    pub panes: HashMap<u32, Pane>,
    /// When somebody last typed in another terminal that shows this window, in Unix seconds.
    pub typed: HashMap<u32, u64>,
    /// Pid and start time of the server. Ids mean nothing in another server.
    pub server: Option<(u32, u64)>,
}

#[derive(Debug)]
pub struct Session {
    pub id: u32,
    pub activity: u64,
    pub other_clients: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Policy {
    /// The terminal that was used last.
    Latest,
    /// We do, and have marked the window for that.
    Ours,
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pane {
    pub pid: u32,
    pub size: (u16, u16),
    pub window: u32,
    /// Who decides about the size of the window.
    pub policy: Policy,
    /// More than one when the window is linked or the sessions are grouped.
    pub sessions: Vec<u32>,
}

/// `ours` are the pids of our own control clients.
pub fn parse(text: &str, ours: impl Fn(u32) -> bool) -> Listing {
    let mut list = Listing::default();
    let mut others: HashMap<u32, u32> = HashMap::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("C\t") {
            let mut f = rest.split('\t');
            if let (Some(session), Some(pid)) = (f.next(), f.next())
                && let Some(session) = id(b'$', session.as_bytes())
                && !pid.parse().is_ok_and(&ours)
            {
                *others.entry(session).or_default() += 1;
                if let Some(window) = f.next().and_then(|w| id(b'@', w.as_bytes()))
                    && let Some(at) = f.next().and_then(|t| t.parse::<u64>().ok())
                {
                    let last = list.typed.entry(window).or_default();
                    *last = at.max(*last);
                }
            }
        } else if let Some(rest) = line.strip_prefix("P\t")
            && pane(rest, &others, &mut list).is_none()
        {
            tracing::warn!("tmux listed a pane in an unknown form");
        }
    }
    list
}

fn pane(row: &str, others: &HashMap<u32, u32>, list: &mut Listing) -> Option<()> {
    let f: [&str; 22] = row.split('\t').collect::<Vec<_>>().try_into().ok()?;
    let [
        pid,
        start,
        session,
        activity,
        window,
        index,
        active,
        width,
        height,
        pane,
        pane_pid,
        pane_active,
        left,
        top,
        cols,
        rows,
        policy,
        session_name,
        window_name,
        command,
        title,
        cwd,
    ] = f;
    let server = (pid.parse().ok()?, start.parse().ok()?);
    let session_num = id(b'$', session.as_bytes())?;
    let pane_num = id(b'%', pane.as_bytes())?;
    let window_num = id(b'@', window.as_bytes())?;
    let entry = TmuxPane {
        id: PaneId(pane.into()),
        pid: pane_pid.parse().ok()?,
        active: pane_active == "1",
        left: left.parse().ok()?,
        top: top.parse().ok()?,
        cols: cols.parse().ok()?,
        rows: rows.parse().ok()?,
        command: command.into(),
        cwd: cwd.into(),
        title: title.into(),
    };
    let new_window = TmuxWindow {
        id: WindowId(window.into()),
        index: index.parse().ok()?,
        name: window_name.into(),
        active: active == "1",
        cols: width.parse().ok()?,
        rows: height.parse().ok()?,
        panes: Vec::new(),
    };
    let activity = activity.parse().ok()?;

    list.server = Some(server);
    let known = list.panes.entry(pane_num).or_insert_with(|| Pane {
        pid: entry.pid,
        size: (entry.cols, entry.rows),
        window: window_num,
        policy: match policy {
            "latest" => Policy::Latest,
            "ours" => Policy::Ours,
            _ => Policy::Other,
        },
        sessions: Vec::new(),
    });
    if !known.sessions.contains(&session_num) {
        known.sessions.push(session_num);
    }

    // tmux lists by session, then window index, then pane, so the current one is always last.
    if list.sessions.last().is_none_or(|s| s.id != session_num) {
        let other_clients = others.get(&session_num).copied().unwrap_or(0);
        list.sessions.push(Session {
            id: session_num,
            activity,
            other_clients,
        });
        list.tree.sessions.push(TmuxSession {
            id: TmuxSessionId(session.into()),
            name: session_name.into(),
            other_clients,
            windows: Vec::new(),
        });
    }
    let windows = &mut list.tree.sessions.last_mut()?.windows;
    if windows.last().is_none_or(|w| w.index != new_window.index) {
        windows.push(new_window);
    }
    windows.last_mut()?.panes.push(entry);
    Some(())
}
