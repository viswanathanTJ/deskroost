// Where a new chat starts: a folder used before, or any other by its path.

import { useEffect, useMemo, useRef, useState } from "react";
import { type Entry, isHidden, join, nameOf, parentOf, shown, sorted, typedPath } from "./files";
import { listAll, sentence } from "./files-api";
import { inShell, startChat } from "./keys";
import { chatsInOrder, getState, go, hub, openChat, useApp, useCurrentPc } from "./state";
import type { Earlier, Recent } from "./talk";
import { Dialog, duration, Icon, focusFirst } from "./ui";

const MOST = 200;

/** First the folder, then a new chat there or one of its earlier ones. */
export function NewChat({ onClose }: { onClose(): void }) {
  const [folder, setFolder] = useState<string | null>(null);
  return folder === null ? <WhichFolder onClose={onClose} choose={setFolder} /> : <WhichChat folder={folder} onClose={onClose} back={() => setFolder(null)} />;
}

function WhichChat({ folder, onClose, back }: { folder: string; onClose(): void; back(): void }) {
  const pc = useCurrentPc();
  const phone = useApp((s) => s.phone);
  const id = pc?.id ?? "";
  const running = useApp((s) => s.data[id]?.chats);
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
  const rows: (Earlier | null)[] = words.length ? [...found, null] : [null, ...found];
  const row = Math.min(at, rows.length - 1);
  useEffect(() => {
    list.current?.querySelector("[aria-selected=true]")?.scrollIntoView({ block: "nearest" });
  }, [row, text]);
  const live = (e: Earlier) => running?.some((c) => c.id === e.id);
  const run = (e: Earlier | null) => {
    onClose();
    if (getState().screen !== "chats") go("chats");
    // Two programs must not write to one chat.
    if (e && live(e)) return void openChat(e.id);
    void startChat(folder, ["claude", ...(e ? ["--resume", inShell(e.id)] : []), options.trim()].filter(Boolean).join(" "));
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
        {rows.map((e, i) => (
          <button key={e?.id ?? "new"} id={`nc-${i}`} className="pali" role="option" aria-selected={i === row} tabIndex={-1} onClick={() => run(e)}>
            <Icon name={e ? "clock" : "plus"} className={e ? "mut" : "c-blue"} />
            <bdi className="grow ell">{e ? e.title : "New chat"}</bdi>
            {e && <small>{live(e) ? "running" : `${duration(Date.now() - e.at)} ago`}</small>}
          </button>
        ))}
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

export function WhichFolder({ onClose, choose, title = "New chat" }: { onClose(): void; choose(folder: string): void; title?: string }) {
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
    // The folder of the open chat first, so Enter alone starts another one there.
    const open = chats.find((c) => c.id && c.id === s.chat);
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
  const words = text.toLowerCase().split(/\s+/).filter(Boolean);
  const before = (recent ?? []).filter((r) => words.every((w) => r.path.toLowerCase().includes(w)));
  const count = typed ? below.length : before.length;
  const row = at === null ? null : Math.min(at, count - 1);

  /** What Enter without a row, or the button, starts in. */
  const exact = typed && (start === "" ? folder : (entries.find((e) => e.name === start) && folder !== null ? join(folder, start) : null));
  const target = typed ? (ready && !(inside && "problem" in inside) ? exact : null) : (before[row ?? 0]?.path ?? null);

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

  const chosen = row === null || row < 0 ? null : typed ? (below[row] && folder !== null ? join(folder, below[row].name) : null) : (before[row]?.path ?? null);
  return (
    <Dialog kind="pal" label={`${title} on ${pc?.name}`} onClose={onClose}>
      <div className="palin">
        <Icon name="folder" />
        <input
          ref={input}
          autoFocus
          role="combobox"
          aria-expanded
          aria-controls="ncl"
          aria-activedescendant={row !== null && row >= 0 ? `nc-${row}` : undefined}
          aria-label={`${title}: the folder`}
          placeholder={phone ? "Search, or type a path" : "Search recent folders, or type a path such as ~/"}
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
              else run(target);
            } else return;
            e.preventDefault();
          }}
        />
        <button className="btn ghost icon only-p" aria-label="Close" onClick={onClose}>
          <Icon name="x" />
        </button>
      </div>
      <div className="pall ncl" id="ncl" role="listbox" aria-label={typed ? "Folders inside" : "Recent folders"} ref={list}>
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
            {before.map((r, i) => (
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
            ))}
            {!recent ? <div className="empty">Loading…</div> : !before.length && <div className="empty">{recent.length ? "No recent folder matches." : "No recent folders."} Type a path such as ~/ to look for one.</div>}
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
        <button className="btn pri" disabled={!target || !pc?.online} onClick={() => run(target)}>
          <span className="ell">{target ? `Open ${shown(phone ? nameOf(target) || "/" : tilde(target))}` : "Open"}</span>
        </button>
      </div>
    </Dialog>
  );
}
