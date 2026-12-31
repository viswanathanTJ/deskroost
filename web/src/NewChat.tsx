// Where a new chat starts: a folder used before, or any other by its path. Or an earlier chat, by its name.
// The same on the Terminal screen, where all of it opens as a terminal.

import { useEffect, useMemo, useRef, useState } from "react";
import { type Entry, isHidden, join, nameOf, parentOf, shown, sorted, typedPath } from "./files";
import { listAll, sentence } from "./files-api";
import { inShell, newTab, startChat } from "./keys";
import { chatsFor, foldersFor } from "./recent";
import { chatsInOrder, currentPane, currentWindow, getState, go, hub, openChat, showPane, useApp, useCurrentPc } from "./state";
import type { Earlier, Recent } from "./talk";
import { chatName, Dialog, duration, Icon, focusFirst } from "./ui";

const MOST = 200;

/** A new chat, or an earlier one to go on with. */
function start(folder: string, id: string | null, options = "") {
  const s = getState();
  const inTerminal = s.screen === "terminal";
  if (!inTerminal && s.screen !== "chats") go("chats");
  // Two programs must not write to one chat.
  const known = id && s.data[s.pc ?? ""]?.chats?.find((c) => c.id === id);
  if (known) return inTerminal && known.pane ? showPane(known.pane) : openChat(id);
  void startChat(folder, ["claude", ...(id ? ["--resume", inShell(id)] : []), options.trim()].filter(Boolean).join(" "));
}

/** First the folder, then a new chat there or one of its earlier ones. */
export function NewChat({ onClose }: { onClose(): void }) {
  const [folder, setFolder] = useState<string | null>(null);
  const inTerminal = useApp((s) => s.screen === "terminal");
  const goOn = (e: Earlier) => {
    onClose();
    start(e.folder, e.id);
  };
  return folder === null ? <WhichFolder title={inTerminal ? "New tab" : "New chat"} onClose={onClose} choose={setFolder} goOn={goOn} /> : <WhichChat folder={folder} onClose={onClose} back={() => setFolder(null)} />;
}

function WhichChat({ folder, onClose, back }: { folder: string; onClose(): void; back(): void }) {
  const pc = useCurrentPc();
  const phone = useApp((s) => s.phone);
  const id = pc?.id ?? "";
  const running = useApp((s) => s.data[id]?.chats);
  const inTerminal = useApp((s) => s.screen === "terminal");
  const [all, setAll] = useState<Earlier[] | null>(null);
  const [text, setText] = useState("");
  const [options, setOptions] = useState("");
  const [at, setAt] = useState(0);
  const list = useRef<HTMLDivElement>(null);
  const search = useRef<HTMLInputElement>(null);
  useEffect(() => {
    let here = true;
    hub.request(id, { op: "talk", do: "earlier", folder }).then(
      (r) => here && setAll(r.is === "earlier" ? r.data : []),
      () => here && setAll([]),
    );
    return () => {
      here = false;
    };
  }, [id, folder]);
  const words = text.toLowerCase().split(/\s+/).filter(Boolean);
  const found = (all ?? []).filter((e) => words.every((w) => e.title.toLowerCase().includes(w)));
  // While searching, the first match is what Enter should take.
  const fresh: (null | "shell")[] = inTerminal ? [null, "shell"] : [null];
  const rows: (Earlier | null | "shell")[] = words.length ? [...found, ...fresh] : [...fresh, ...found];
  const row = Math.min(at, rows.length - 1);
  useEffect(() => {
    list.current?.querySelector("[aria-selected=true]")?.scrollIntoView({ block: "nearest" });
  }, [row, text]);
  const live = (e: Earlier) => running?.some((c) => c.id === e.id);
  const run = (e: Earlier | null | "shell") => {
    onClose();
    if (e === "shell") void newTab(folder);
    else start(folder, e?.id ?? null, options);
  };
  const keys = (e: React.KeyboardEvent) => {
    if (e.nativeEvent.isComposing) return;
    if (e.key === "ArrowDown") setAt(Math.min(rows.length - 1, row + 1));
    else if (e.key === "ArrowUp") setAt(Math.max(0, row - 1));
    else if (e.key === "Enter") run(rows[row] ?? null);
    else return;
    e.preventDefault();
  };
  return (
    <Dialog kind="pal" label={`Chat in ${nameOf(folder)}`} onClose={onClose}>
      <div className="palin">
        <button className="btn ghost icon" aria-label="Another folder" title="Another folder" onClick={back} onKeyDown={(e) => {
            if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
            keys(e);
            search.current?.focus();
          }}>
          <Icon name="back" />
        </button>
        <input
          ref={(el) => {
            search.current = el;
            if (!phone) focusFirst(el);
          }}
          role="combobox"
          aria-expanded
          aria-controls="ncl"
          aria-activedescendant={`nc-${row}`}
          aria-label={`Search earlier chats in ${nameOf(folder)}`}
          placeholder={`Search earlier chats in ${shown(nameOf(folder) || "/")}`}
          autoComplete="off"
          autoCapitalize="off"
          spellCheck={false}
          value={text}
          onChange={(e) => {
            setText(e.target.value);
            setAt(0);
          }}
          onKeyDown={(e) => {
            if ((e.key === "Backspace" || e.key === "ArrowLeft") && !text) {
              e.preventDefault();
              back();
            } else keys(e);
          }}
        />
        <button className="btn ghost icon only-p" aria-label="Close" onClick={onClose}>
          <Icon name="x" />
        </button>
      </div>
      <div className="pall ncl" id="ncl" role="listbox" aria-label="New or earlier chat" ref={list}>
        {rows.map((e, i) => {
          const old = e === "shell" ? null : e;
          return (
            <button key={old?.id ?? (e ? "shell" : "new")} id={`nc-${i}`} className="pali" role="option" aria-selected={i === row} tabIndex={-1} onClick={() => run(e)}>
              <Icon name={old ? "clock" : e ? "term" : "plus"} className={old ? "mut" : "c-blue"} />
              <bdi className="grow ell">{old ? old.title : e ? "Terminal without Claude" : "New chat"}</bdi>
              {old && <small>{live(old) ? "running" : `${duration(Date.now() - old.at)} ago`}</small>}
            </button>
          );
        })}
        {!all && <div className="empty">Loading earlier chats…</div>}
        {all && !found.length && <div className="empty">{all.length ? "No earlier chat matches." : "No earlier chats in this folder."}</div>}
      </div>
      <label className="df ncf">
        <span className="mut">Options</span>
        <input className="inp grow mono" placeholder="--model opus" title="Added to the claude command" autoComplete="off" autoCapitalize="off" spellCheck={false} value={options} onChange={(e) => setOptions(e.target.value)} onKeyDown={keys} />
      </label>
    </Dialog>
  );
}

type Chat = Earlier & { live: boolean };
/** Chats of all folders. Those that run come first, by the name they have now. */
function useChats(pc: string, wanted: boolean) {
  const running = useApp((s) => s.data[pc]?.chats);
  const [earlier, setEarlier] = useState<Earlier[] | null>(null);
  useEffect(() => {
    if (!wanted) return;
    let here = true;
    const put = (all: Earlier[]) => here && setEarlier(all);
    hub.request(pc, { op: "talk", do: "earlier", folder: "" }).then((r) => put(r.is === "earlier" ? r.data : []), () => put([]));
    return () => {
      here = false;
    };
  }, [pc, wanted]);
  const all = useMemo((): Chat[] => {
    const live = wanted ? (running ?? []).flatMap((c) => (c.id ? [{ id: c.id, title: chatName(c), folder: c.cwd, at: 0, live: true }] : [])) : [];
    const ids = new Set(live.map((c) => c.id));
    return [...live, ...(earlier ?? []).filter((e) => !ids.has(e.id)).map((e) => ({ ...e, live: false }))];
  }, [running, earlier, wanted]);
  return { all, loading: wanted && !earlier };
}

/** With `goOn` it finds chats by name as well. */
export function WhichFolder({ onClose, choose, goOn, title = "New chat" }: { onClose(): void; choose(folder: string): void; goOn?(e: Earlier): void; title?: string }) {
  const pc = useCurrentPc();
  const phone = useApp((s) => s.phone);
  const id = pc?.id ?? "";
  const [recent, setRecent] = useState<Recent[] | null>(null);
  const [home, setHome] = useState("");
  const [text, setText] = useState("");
  /** `null`: the folder that is typed itself. */
  const [at, setAt] = useState<number | null>(0);
  const [inside, setInside] = useState<{ folder: string; entries: Entry[] } | { folder: string; problem: string } | null>(null);
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const tilde = (path: string) => (home && (path === home || path.startsWith(`${home}/`)) ? `~${path.slice(home.length)}` : path);

  useEffect(() => {
    let here = true;
    const s = getState();
    const chats = chatsInOrder(s.data[id]);
    // The folder of the open chat or terminal first, so Enter alone starts another one there.
    const open = s.screen === "terminal" ? currentWindow()?.panes.find((p) => p.id === currentPane()) : chats.find((c) => c.id && c.id === s.chat);
    const now = [...(open ? [open] : []), ...chats].map((c) => ({ path: c.cwd, at: 0 }));
    const put = (known: Recent[]) => {
      const seen = new Set<string>();
      const times = new Map(known.map((r) => [r.path, r.at]));
      const all = [...now.slice(0, open ? 1 : 0), ...known, ...now].filter((r) => !seen.has(r.path) && seen.add(r.path));
      if (here) setRecent(all.map((r) => ({ path: r.path, at: times.get(r.path) ?? 0 })));
    };
    hub.request(id, { op: "talk", do: "folders" }).then((r) => put(r.is === "folders" ? r.data : []), () => put([]));
    listAll(id, null, () => {}, () => here).then((f) => here && f && setHome(f.path), () => {});
    return () => {
      here = false;
    };
  }, [id]);

  const typed = useMemo(() => typedPath(text, home), [text, home]);
  const folder = typed?.folder ?? null;
  useEffect(() => {
    if (folder === null) return setInside(null);
    let here = true;
    listAll(id, folder, () => {}, () => here).then(
      (f) => here && f && setInside({ folder, entries: sorted(f.entries.filter((e) => e.kind === "folder"), { key: "name", down: false }) }),
      (e: unknown) => here && setInside({ folder, problem: /no longer exists/.test(sentence(e)) ? "There is no such folder." : sentence(e) }),
    );
    return () => {
      here = false;
    };
  }, [id, folder]);

  const ready = !!typed && inside?.folder === folder;
  const entries = ready && inside && "entries" in inside ? inside.entries : [];
  const start = typed?.start ?? "";
  const below = entries
    .filter((e) => (start ? e.name.toLowerCase().startsWith(start.toLowerCase()) : true) && (start.startsWith(".") || !isHidden(e.name)))
    .slice(0, MOST);
  const { all: chats, loading } = useChats(id, !!goOn);
  const { only, found, more } = useMemo(() => chatsFor(typed || !goOn ? [] : chats, goOn ? text : ""), [typed, chats, text, goOn]);
  const { near, far } = useMemo(() => (only ? { near: [], far: [] } : foldersFor(recent ?? [], text)), [only, recent, text]);
  /** Folders first, then a few chats, then folders that only lie in one of this name. */
  const rows: (Recent | Chat)[] = [...near, ...found, ...far];
  const count = typed ? below.length : rows.length;
  const row = at === null ? null : Math.min(at, count - 1);
  const now = typed ? undefined : rows[row ?? 0];
  const chat = now && "id" in now ? now : undefined;
  const recentNow = now && "path" in now ? now.path : null;

  /** What Enter without a row, or the button, starts in. */
  const exact = typed && (start === "" ? folder : (entries.find((e) => e.name === start) && folder !== null ? join(folder, start) : null));
  const target = typed ? (ready && !(inside && "problem" in inside) ? exact : null) : recentNow;

  const write = (next: string) => {
    setText(next);
    // A finished folder is a choice in itself; half a name points at what fits.
    setAt(/^[/~]/.test(next) && (next.endsWith("/") || next === "~") ? null : 0);
  };
  const enter = (path: string) => {
    write(path === "/" ? "/" : `${tilde(path)}/`);
    if (!phone) input.current?.focus();
  };
  const run = (path: string | null) => {
    if (path) choose(path);
  };
  useEffect(() => {
    list.current?.querySelector("[aria-selected=true]")?.scrollIntoView({ block: "nearest" });
  }, [row, text]);

  const chosen = row === null || row < 0 ? null : typed ? (below[row] && folder !== null ? join(folder, below[row].name) : null) : recentNow;
  const folderRow = (r: Recent, i: number) => (
    <div className="ncrow" key={r.path}>
      <button id={`nc-${i}`} className="pali" role="option" aria-selected={i === row} tabIndex={-1} onClick={() => run(r.path)}>
        <Icon name="folder" className="c-blue" />
        <span className="two grow">
          <bdi className="ell">{shown(nameOf(r.path) || "/")}</bdi>
          <small className="ell">{shown(tilde(r.path))}</small>
        </span>
        {r.at > 0 && <small>{duration(Date.now() - r.at)} ago</small>}
      </button>
      <button className="btn ghost icon" tabIndex={-1} aria-label={`Folders in ${shown(nameOf(r.path))}`} title="Look inside (→ or Tab)" onClick={() => enter(r.path)}>
        <Icon name="chevr" />
      </button>
    </div>
  );
  return (
    <Dialog kind="pal" label={`${title} on ${pc?.name}`} onClose={onClose}>
      <div className="palin">
        <Icon name={goOn ? "search" : "folder"} />
        <input
          ref={input}
          autoFocus
          role="combobox"
          aria-expanded
          aria-controls="ncl"
          aria-activedescendant={row !== null && row >= 0 ? `nc-${row}` : undefined}
          aria-label={goOn ? `${title}: the folder, or the name of a chat` : `${title}: the folder`}
          placeholder={goOn ? (phone ? "Folder or chat, c: only chats" : "Search folders and chats, c: for chats only, ~/ for a path") : phone ? "Search, or type a path" : "Search recent folders, or type a path such as ~/"}
          autoComplete="off"
          autoCapitalize="off"
          spellCheck={false}
          value={text}
          onChange={(e) => write(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "ArrowDown") setAt(Math.min(count - 1, (row ?? -1) + 1));
            else if (e.key === "ArrowUp") setAt(typed && start === "" && (row ?? 0) <= 0 ? null : Math.max(0, (row ?? 0) - 1));
            else if (((e.key === "Tab" && !e.shiftKey) || (e.key === "ArrowRight" && e.currentTarget.selectionStart === text.length)) && (chosen || below[0])) enter(chosen ?? join(folder ?? "/", below[0]?.name ?? ""));
            else if (e.key === "Enter") {
              if (typed && chosen && chosen !== exact) enter(chosen);
              else if (chat) goOn?.(chat);
              else run(target);
            } else return;
            e.preventDefault();
          }}
        />
        <button className="btn ghost icon only-p" aria-label="Close" onClick={onClose}>
          <Icon name="x" />
        </button>
      </div>
      <div className="pall ncl" id="ncl" role="listbox" aria-label={typed ? "Folders inside" : only ? "Chats" : found.length ? "Recent folders and chats" : "Recent folders"} ref={list}>
        {typed ? (
          <>
            {folder !== "/" && folder !== null && (
              <button className="pali" tabIndex={-1} onClick={() => enter(parentOf(folder))}>
                <Icon name="back" />
                <span className="grow mut">Up to {shown(tilde(parentOf(folder)))}</span>
              </button>
            )}
            {below.map((e, i) => (
              <button key={e.name} id={`nc-${i}`} className="pali" role="option" aria-selected={i === row} tabIndex={-1} onClick={() => enter(join(folder ?? "/", e.name))}>
                <Icon name="folder" className="c-blue" />
                <bdi className="grow ell">{shown(e.name)}</bdi>
                <Icon name="chevr" className="mut" />
              </button>
            ))}
            {!ready ? <div className="empty">Loading…</div> : inside && "problem" in inside ? <div className="empty">{inside.problem}</div> : !below.length && <div className="empty">{start ? "No folder starts like this." : "No folders inside."}</div>}
          </>
        ) : (
          <>
            {near.map(folderRow)}
            {found.length > 0 && !only && <div className="nchead">Chats</div>}
            {found.map((c, n) => ({ c, i: n + near.length })).map(({ c, i }) => (
              <div className="ncrow" key={c.id}>
                <button id={`nc-${i}`} className="pali" role="option" aria-selected={i === row} tabIndex={-1} onClick={() => goOn?.(c)}>
                  <Icon name={c.live ? "talk" : "clock"} className={c.live ? "c-green" : "mut"} />
                  <span className="two grow">
                    <bdi className="ell">{c.title}</bdi>
                    <small className="ell">{shown(tilde(c.folder))}</small>
                  </span>
                  <small>{c.live ? "running" : `${duration(Date.now() - c.at)} ago`}</small>
                </button>
              </div>
            ))}
            {more > 0 &&
              (only ? (
                <div className="nchead">{more} more chats. Type more of the name</div>
              ) : (
                <button className="pali ncmore" tabIndex={-1} onClick={() => (write(`c:${text.trim()}`), input.current?.focus())}>
                  <Icon name="search" className="mut" />
                  <span className="grow mut ell">
                    {more} more {more === 1 ? "chat" : "chats"}: <span className="mono">c:{text.trim()}</span>
                  </span>
                </button>
              ))}
            {far.length > 0 && <div className="nchead">Folders inside</div>}
            {far.map((r, n) => folderRow(r, n + near.length + found.length))}
            {!recent || (loading && text && !count) ? <div className="empty">Loading…</div> : !count && <div className="empty">{only ? "No chat has this name." : !recent.length ? "No recent folders." : goOn ? "No chat or recent folder matches." : "No recent folder matches."}{!only && " Type a path such as ~/ to look for one."}</div>}
          </>
        )}
      </div>
      <div className="df ncf">
        {!typed && (
          <button className="btn" onClick={() => enter(home || "/")}>
            <Icon name="folder" />
            Other folder
          </button>
        )}
        <span className="grow" />
        <button className="btn pri" disabled={!(chat || target) || !pc?.online} onClick={() => (chat ? goOn?.(chat) : run(target))}>
          <span className="ell">{chat ? `${chat.live ? "Open" : "Go on with"} ${chat.title}` : target ? `Open ${shown(phone ? nameOf(target) || "/" : tilde(target))}` : "Open"}</span>
        </button>
      </div>
    </Dialog>
  );
}
