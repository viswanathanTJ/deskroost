// What a chat works on: the files of its folder, what changed in them, and one file beside the messages.

import { type DragEvent, Fragment, type KeyboardEvent, type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { closeDoc, growDoc, NONE, openDoc } from "../docs";
import { languageOf, painter, type Piece } from "../code";
import { later, tellClaude, toBox } from "../focus";
import { useKept, useLoad } from "./again";
import { Title } from "./Side";
import { Pieces } from "./Painted";
import { type Entry, isIn, join, nameOf, parentOf, shown, sorted, tidy } from "../files";
import { ask, filesDropped, sentence, upload } from "../files-api";
import { inTab } from "../new-tab";
import { findNames, locate, openPath, tabAddress } from "../open-path";
import { fitting } from "../paths";
import { type Change, type Diff, type Line, linesOf, MARK, type State } from "../git";
import { hub, openFile, setState, showPane, useApp, usePcData, windowsOf } from "../state";
import { Icon, Segments, shortPath } from "../ui";
import { addDocked, claudesIn, dockedIn, madeFor, setDock, dockOf, shownIn } from "../docks";
import { closeTab } from "./ending";
import { DockedPane } from "./Terminal";
import { useUploads, Work } from "./disk/browse-jobs";
import { FileBody } from "./disk/FileView";
import { kindOf } from "./disk/preview";

export type Git = { is: "loading" } | { is: "none" } | { is: "missing" } | { is: "problem"; text: string } | { is: "state"; state: State };
const WORKS_EVERY = 5_000;
const RESTS_EVERY = 30_000;

/** What changed in the folder. Looks more often while Claude works. `round` counts up when files may have changed. */
export function useGit(pc: string, folder: string | null, works: boolean) {
  const [git, setGit] = useState<Git>({ is: "loading" });
  const [round, setRound] = useState(0);
  const look = useCallback(async () => {
    if (!folder) return;
    try {
      const r = await hub.request(pc, { op: "git", do: "state", folder });
      if (r.is === "state") setGit({ is: "state", state: r.data });
      else if (r.is !== "diff") setGit({ is: r.is });
    } catch (e) {
      // What was there before is better than nothing.
      setGit((g) => (g.is === "state" ? g : { is: "problem", text: sentence(e) }));
    }
    setRound((n) => n + 1);
  }, [pc, folder]);
  useEffect(() => {
    let on = true;
    let timer = 0;
    const again = async () => {
      if (document.visibilityState === "visible") await look();
      if (on) timer = window.setTimeout(again, works ? WORKS_EVERY : RESTS_EVERY);
    };
    void again();
    const back = () => document.visibilityState === "visible" && void look();
    document.addEventListener("visibilitychange", back);
    return () => {
      on = false;
      clearTimeout(timer);
      document.removeEventListener("visibilitychange", back);
    };
  }, [look, works]);
  return { git, round, look };
}
export type GitView = ReturnType<typeof useGit>;
const changesOf = (git: Git) => (git.is === "state" ? git.state.changes : []);
const full = (git: Git, c: Change) => join(git.is === "state" ? git.state.root : "/", c.path);
export const countOf = (git: Git) => changesOf(git).length;

/** Up and down go from row to row. */
function rowKeys(e: KeyboardEvent<HTMLElement>, more?: (key: string, on: HTMLElement) => boolean) {
  if (e.ctrlKey || e.altKey || e.metaKey) return;
  const all = [...e.currentTarget.querySelectorAll<HTMLElement>("[data-row]:not(:disabled)")];
  const on = document.activeElement as HTMLElement;
  const at = all.indexOf(on);
  if (at < 0) return;
  if (e.key === "ArrowDown") all[Math.min(all.length - 1, at + 1)]?.focus();
  else if (e.key === "ArrowUp") all[Math.max(0, at - 1)]?.focus();
  else if (e.key === "Home") all[0]?.focus();
  else if (e.key === "End") all.at(-1)?.focus();
  else if (e.key === "Escape") toBox();
  else if (!more?.(e.key, on)) return;
  e.preventDefault();
  e.stopPropagation();
}

const Counts = ({ c }: { c: Change }) => (
  <span className="wcount num">
    {!!c.added && <span className="c-green">+{c.added}</span>} {!!c.removed && <span className="c-red">−{c.removed}</span>}
  </span>
);
const Mark = ({ c }: { c: Change }) => (
  <span className={`wmark ${MARK[c.what].colour}`} title={MARK[c.what].name}>
    <span aria-hidden>{MARK[c.what].letter}</span>
    <span className="sr">{MARK[c.what].name}</span>
  </span>
);

// ------------------------------------------------------------ changes

/** `then`: after a file was opened. */
export function Changes({ view, now, then }: { view: GitView; now: string | undefined; then?(): void }) {
  const { git, look } = view;
  let body: ReactNode;
  if (git.is === "loading") body = <p className="tnote">Loading…</p>;
  else if (git.is === "none") body = <p className="tnote">This folder is not under git.</p>;
  else if (git.is === "missing") body = <p className="tnote">git is not installed on this PC.</p>;
  else if (git.is === "problem") body = <p className="tnote">{git.text}</p>;
  else {
    const { changes, cut } = git.state;
    body = (
      <>
        {!changes.length && <p className="tnote">Nothing has changed since the last commit.</p>}
        <div className="wrows" role="group" aria-label="Changed files" onKeyDown={(e) => rowKeys(e)}>
          {changes.map((c, i) => {
            const path = full(git, c);
            return (
              <button key={c.path} className="wrow" data-row={i} disabled={c.folder} aria-current={path === now || undefined} title={c.folder ? `${shown(c.path)}: a repository of its own` : `${shown(c.path)}: ${MARK[c.what].name}${c.from ? ` from ${shown(c.from)}` : ""}${c.staged ? ", staged" : ""}`} onClick={() => (openDoc(path, "changes"), then?.())}>
                <Mark c={c} />
                <span className="ell">{shown(nameOf(c.path))}</span>
                <small className="ell grow">{c.folder ? "own repository" : c.path.includes("/") ? shown(parentOf(c.path)) : ""}</small>
                <Counts c={c} />
              </button>
            );
          })}
        </div>
        {cut && <p className="tnote">There are more changes than these.</p>}
      </>
    );
  }
  return (
    <>
      <PartHead name="Changes" text={branchText(git)} again={() => void look()} />
      <div className="tfill">{body}</div>
    </>
  );
}
const branchText = (git: GitView["git"]) => {
  if (git.is !== "state") return "";
  const { branch, ahead, behind } = git.state;
  return [branch ?? "No branch", ahead > 0 && `${ahead} to push`, behind > 0 && `${behind} to pull`].filter(Boolean).join(" · ");
};
function PartHead({ name, text, again, children }: { name: string; text?: string; again(): void; children?: ReactNode }) {
  const phone = useApp((s) => s.phone);
  const load = (
    <>
      {children}
      <button className="btn ghost icon" aria-label="Load again" title="Load again" onClick={again}>
        <Icon name="refresh" />
      </button>
    </>
  );
  if (!phone) return (
    <>
      <Title name={name}>{load}</Title>
      {text && <p className="tsub ell mut" title={text}>{text}</p>}
    </>
  );
  return (
    <header className="whead">
      <h2 className="sr">{name}</h2>
      <span className="grow ell mut">{text}</span>
      {load}
    </header>
  );
}

// ------------------------------------------------------------ files

/** Folders that are open in the tree, by PC and chat folder. */
const UNFOLDED = new Map<string, Set<string>>();
const MOST_ROWS = 400;

export function Files({ pc, cwd, view, now, then }: { pc: string; cwd: string; view: GitView; now: string | undefined; then?(): void }) {
  const key = `${pc} ${cwd}`;
  const [open, setOpen] = useState(() => UNFOLDED.get(key) ?? new Set<string>());
  const [again, setAgain] = useState(0);
  const toggle = (path: string, on = !open.has(path)) => {
    const next = new Set(open);
    if (on) next.add(path);
    else next.delete(path);
    UNFOLDED.set(key, next);
    setOpen(next);
  };
  /** The one row that Tab goes to. */
  const [at, setAt] = useState<string | null>(null);
  const tree = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (at !== null && !tree.current?.querySelector(`[data-path="${CSS.escape(at)}"]`)) setAt(null);
  });
  const text = useApp((s) => (s.seek?.pc === pc && s.seek.cwd === cwd ? s.seek.text : ""));
  const searched = !!text.trim();
  const found = useFound(pc, cwd, text.trim());
  const { hits } = found;
  /** Back to the tree, open down to this folder. */
  const unfold = (path: string, mark = path) => {
    const next = new Set(open);
    for (let p = path; p !== cwd && p !== "/"; p = parentOf(p)) next.add(p);
    UNFOLDED.set(key, next);
    setOpen(next);
    setState({ seek: null });
    later(`.wrows [data-path="${CSS.escape(mark)}"]`);
  };
  const wanted = useApp((s) => (s.locate?.pc === pc && isIn(s.locate.path, cwd) ? s.locate.path : null));
  useEffect(() => {
    if (wanted === null) return;
    setState({ locate: null });
    unfold(parentOf(wanted), wanted);
  }, [wanted]);
  const { git, look } = view;
  const marks = useMemo(() => new Map(changesOf(git).map((c) => [full(git, c), c])), [git]);
  /** Folders with a change somewhere below. */
  const touched = useMemo(() => {
    const all = new Set<string>();
    for (const path of marks.keys()) for (let p = parentOf(path); p !== "/" && !all.has(p); p = parentOf(p)) all.add(p);
    return all;
  }, [marks]);
  const picker = useRef<HTMLInputElement>(null);
  /** The folder that the chosen files go to. */
  const into = useRef(cwd);
  const choose = (folder: string) => {
    into.current = folder;
    picker.current?.click();
  };
  const send = (folder: string, files: File[]) => {
    if (!files.length) return;
    // What arrives in it is to be seen.
    if (folder !== cwd) toggle(folder, true);
    upload(pc, folder, files);
  };
  /** The folder below the files that are dragged over the panel. */
  const [over, setOver] = useState<string | null>(null);
  const folderAt = (e: DragEvent) => {
    const row = e.target instanceof Element ? e.target.closest<HTMLElement>("[data-path]") : null;
    const { path, folder } = row?.dataset ?? {};
    return path === undefined ? cwd : folder ? path : parentOf(path);
  };
  const arrived = useUploads().filter((u) => u.state === "done" && u.pc === pc && isIn(u.folder, cwd)).length;
  useEffect(() => {
    if (!arrived) return;
    const timer = setTimeout(() => {
      setAgain((n) => n + 1);
      void look();
    }, 300);
    return () => clearTimeout(timer);
  }, [arrived]);
  // The list of a folder is read again when files came or went.
  const names = [...marks.values()].map((c) => `${c.what} ${c.path}`).join("\n");
  return (
    <div
      className="wfiles"
      onDragOver={(e) => {
        if (!e.dataTransfer.types.includes("Files")) return;
        e.preventDefault();
        setOver(folderAt(e));
      }}
      onDragLeave={(e) => !e.currentTarget.contains(e.relatedTarget as Node | null) && setOver(null)}
      onDrop={(e) => {
        if (!e.dataTransfer.types.includes("Files")) return;
        e.preventDefault();
        setOver(null);
        send(folderAt(e), filesDropped(e.dataTransfer));
      }}
    >
      <PartHead
        name="Files"
        text={shortPath(cwd)}
        again={() => {
          setAgain((n) => n + 1);
          void look();
        }}
      >
        <button className="btn ghost icon" aria-label="Upload files" title={`Upload files to ${shown(nameOf(cwd))}. Or drop them on a folder here`} onClick={() => choose(cwd)}>
          <Icon name="up" />
        </button>
      </PartHead>
      <input
        ref={picker}
        type="file"
        multiple
        hidden
        onChange={(e) => {
          send(into.current, [...(e.target.files ?? [])]);
          e.target.value = "";
        }}
      />
      <FindFile pc={pc} cwd={cwd} text={text} hits={hits} then={then} unfold={unfold} />
      <div className={`tfill ${over === cwd ? "brdrop" : ""}`}>
      {searched ? <Hits cwd={cwd} text={text} found={found} now={now} then={then} unfold={unfold} /> : <div
        className="wrows"
        role="tree"
        ref={tree}
        onFocus={(e) => e.target.dataset.path !== undefined && setAt(e.target.dataset.path)}
        aria-label={`Files in ${shortPath(cwd)}`}
        onKeyDown={(e) =>
          rowKeys(e, (k, on) => {
            const { path = "", folder } = on.dataset;
            const rows = [...e.currentTarget.querySelectorAll<HTMLElement>("[data-row]:not(:disabled)")];
            if (k === "ArrowRight" && folder && open.has(path)) {
              const next = rows[rows.indexOf(on) + 1];
              if (next?.dataset.path && parentOf(next.dataset.path) === path) next.focus();
            } else if (k === "ArrowRight" && folder) toggle(path, true);
            else if (k === "ArrowLeft" && folder && open.has(path)) toggle(path, false);
            else if (k === "u") choose(folder ? path : parentOf(path));
            else if (k === "ArrowLeft") [...e.currentTarget.querySelectorAll<HTMLElement>("[data-row]")].find((r) => r.dataset.path === parentOf(path))?.focus();
            else return false;
            return true;
          })
        }
      >
        <Level pc={pc} folder={cwd} depth={0} open={open} toggle={toggle} marks={marks} touched={touched} now={now} at={at} then={then} fresh={`${again} ${names}`} over={over} choose={choose} />
      </div>}
      </div>
      {over !== null && <p className="tnote" role="status">Let go to upload to “{shown(nameOf(over))}”</p>}
      <Work pc={pc} jobs={[]} />
    </div>
  );
}

interface FoundNames {
  hits: Entry[];
  done: boolean;
  cut: boolean;
  problem: string;
}
const NOTHING: FoundNames = { hits: [], done: false, cut: false, problem: "" };
/** Nobody reads more rows than these. */
const MOST_HITS = 200;
/** Typing goes on for a moment before the PC is asked. */
const TYPED = 200;
/** A path from the top or from home is opened and not looked for. */
const isWhole = (text: string) => /^(~|\/|file:)/.test(text);
/** What to look for: a path without `./` and what is too much. */
const wantedIn = (text: string) => (isWhole(text) ? "" : tidy(text).slice(1));

/** Looks below `cwd` for names, again with each change of the text. */
function useFound(pc: string, cwd: string, text: string): FoundNames {
  const [found, setFound] = useState(NOTHING);
  const want = wantedIn(text);
  // The PC compares names. The folders of a path are compared here.
  const name = nameOf(want);
  useEffect(() => {
    setFound(NOTHING);
    if (!name) return;
    let on = true;
    const timer = window.setTimeout(() => {
      findNames(pc, cwd, name, (hits, done, cut) => setFound({ hits, done, cut, problem: "" }), () => on).catch((e: unknown) => on && setFound((f) => ({ ...f, done: true, problem: sentence(e) })));
    }, TYPED);
    return () => {
      on = false;
      clearTimeout(timer);
    };
  }, [pc, cwd, name]);
  return useMemo(() => ({ ...found, hits: want ? fitting(found.hits, want) : [] }), [found, want]);
}
function FindFile({ pc, cwd, text, hits, then, unfold }: { pc: string; cwd: string; text: string; hits: Entry[]; then?(): void; unfold(path: string): void }) {
  const set = (text: string) => setState({ seek: text ? { pc, cwd, text } : null });
  const whole = async (path: string) => {
    if (!(await openPath(pc, cwd, path))) return;
    set("");
    then?.();
  };
  return (
    <form
      className="field wfind"
      role="search"
      onSubmit={(e) => {
        e.preventDefault();
        const first = hits[0];
        if (isWhole(text.trim())) void whole(text.trim());
        else if (first) take(cwd, first, unfold, then);
      }}
    >
      <Icon name="search" />
      <input
        aria-label="Find a file, or paste a path"
        placeholder="Find a file or paste a path"
        value={text}
        autoComplete="off"
        autoCapitalize="off"
        spellCheck={false}
        enterKeyHint="search"
        data-clears={text || undefined}
        onFocus={(e) => e.target.select()}
        onChange={(e) => set(e.target.value)}
        onPaste={(e) => {
          const path = e.clipboardData.getData("text/plain").trim();
          // A whole path needs no further key.
          if (text || !isWhole(path) || path.includes("\n")) return;
          e.preventDefault();
          set(path);
          void whole(path);
        }}
        onKeyDown={(e) => {
          if (e.key === "Escape" && text) set("");
          else if (e.key === "ArrowDown") e.currentTarget.closest("form")?.parentElement?.querySelector<HTMLElement>(".wrows [data-row]:not(:disabled)")?.focus();
          else return;
          e.preventDefault();
          e.stopPropagation();
        }}
      />
      {text && (
        <button type="button" className="btn ghost icon" aria-label="Clear the search" title="Clear (Esc)" onClick={(e) => (e.currentTarget.form?.querySelector("input")?.focus(), set(""))}>
          <Icon name="x" />
        </button>
      )}
    </form>
  );
}
/** A file opens, and a folder is shown among the others. */
function take(cwd: string, e: Entry, unfold: (path: string) => void, then?: () => void) {
  const path = join(cwd, e.name);
  if (e.kind === "folder") return unfold(path);
  openDoc(path, "file");
  then?.();
}
function Hits({ cwd, text, found, now, then, unfold }: { cwd: string; text: string; found: FoundNames; now: string | undefined; then?(): void; unfold(path: string): void }) {
  const { hits, done, cut, problem } = found;
  if (isWhole(text)) return <p className="tnote">Enter opens this path.</p>;
  if (problem) return <p className="tnote">{problem}</p>;
  return (
    <>
      <div className="wrows" role="group" aria-label="Found files" onKeyDown={(e) => rowKeys(e)}>
        {hits.slice(0, MOST_HITS).map((e, i) => {
          const path = join(cwd, e.name);
          return (
            <button key={e.name} className="wrow" data-row={i} disabled={e.kind === "broken" || e.kind === "other"} aria-current={path === now || undefined} title={shown(e.name)} onClick={() => take(cwd, e, unfold, then)}>
              <Icon name={e.kind === "folder" ? "folder" : "file"} />
              <span className="ell">{shown(nameOf(e.name))}</span>
              <small className="ell grow">{e.name.includes("/") ? shown(parentOf(e.name)) : ""}</small>
            </button>
          );
        })}
      </div>
      <p className="tnote" role="status">
        {!done ? "Searching…" : !hits.length ? "No file or folder here has this name." : cut || hits.length > MOST_HITS ? "There are more. Type more of the name." : ""}
      </p>
    </>
  );
}
function Level(p: { pc: string; folder: string; depth: number; open: Set<string>; toggle(path: string): void; marks: Map<string, Change>; touched: Set<string>; now: string | undefined; at: string | null; then?(): void; fresh: string; over: string | null; choose(folder: string): void }) {
  const { pc, folder, depth, open, marks } = p;
  const [entries, setEntries] = useState<Entry[] | null>(null);
  const [problem, setProblem] = useState("");
  useEffect(() => {
    let on = true;
    ask(pc, { do: "list", folder }, "folder").then(
      (f) => {
        if (!on || !f) return;
        setEntries(sorted(f.entries, { key: "name", down: false }));
        setProblem("");
      },
      (e: unknown) => on && setProblem(sentence(e)),
    );
    return () => {
      on = false;
    };
  }, [pc, folder, p.fresh]);
  const indent = { paddingLeft: 8 + depth * 14 };
  if (problem) return <p className="tnote">{problem}</p>;
  if (!entries) return depth ? null : <p className="tnote">Loading…</p>;
  if (!entries.length) return <p className="wempty mut" style={{ paddingLeft: 30 + depth * 14 }}>Empty</p>;
  return (
    <>
      {entries.slice(0, MOST_ROWS).map((e, i) => {
        const path = join(folder, e.name);
        const isFolder = e.kind === "folder";
        const c = marks.get(path);
        const row = (
          <button
            className={`wrow ${e.name.startsWith(".") ? "dim" : ""} ${p.over === path ? "over" : ""}`}
            style={indent}
            role="treeitem"
            tabIndex={(p.at === null ? depth === 0 && i === 0 : p.at === path) ? 0 : -1}
            aria-level={depth + 1}
            aria-expanded={isFolder ? open.has(path) : undefined}
            aria-current={path === p.now || undefined}
            data-row={depth}
            data-path={path}
            data-folder={isFolder || undefined}
            disabled={e.kind === "broken" || e.kind === "other"}
            title={shown(e.name)}
            onClick={() => (isFolder ? p.toggle(path) : (openDoc(path, "file"), p.then?.()))}
          >
            <Icon name={isFolder ? "chevr" : "file"} />
            <span className={`ell grow ${c ? MARK[c.what].colour : ""}`}>{shown(e.name)}</span>
            {c ? <Mark c={c} /> : isFolder && p.touched.has(path) && <span className="wdot" role="img" aria-label="has changes" />}
          </button>
        );
        return (
          <Fragment key={path}>
            {isFolder ? (
              <div className="wline" role="none">
                {row}
                <button className="btn ghost icon" tabIndex={-1} aria-label={`Upload files to ${shown(e.name)}`} title={`Upload files to ${shown(e.name)} (U)`} onClick={() => p.choose(path)}>
                  <Icon name="up" />
                </button>
              </div>
            ) : row}
            {isFolder && open.has(path) && <Level {...p} folder={path} depth={depth + 1} />}
          </Fragment>
        );
      })}
      {entries.length > MOST_ROWS && <p className="wempty mut" style={indent}>{entries.length - MOST_ROWS} more. The Disk screen shows all.</p>}
    </>
  );
}

// ------------------------------------------------------------ one file beside the messages

const WIDTH = "deskroost-doc-width";
const usualWidth = () => Number(localStorage.getItem(WIDTH)) || 560;

export function Beside({ pc, chat, cwd, view }: { pc: string; chat: string; cwd: string; view: GitView }) {
  const docs = useApp((s) => s.docs[`${pc} ${chat}`] ?? NONE);
  const phone = useApp((s) => s.phone);
  const [source, setSource] = useState(false);
  const box = useRef<HTMLElement>(null);
  const [width, setWidth] = useState(usualWidth);
  const path = docs.paths[docs.at];
  const kept = useKept(docs.hidden ? undefined : path, () => (path === undefined || docs.hidden ? !phone && toBox() : later(".tdoc .dtab [aria-current=true]")));
  if (path === undefined || docs.hidden) return null;
  const { git } = view;
  const change = changesOf(git).find((c) => full(git, c) === path);
  const as = change?.what === "deleted" ? "changes" : change ? (docs.as[path] ?? "changes") : "file";
  const kind = kindOf(path);
  const keep = (n: number) => {
    const w = Math.round(Math.max(300, Math.min((box.current?.parentElement?.clientWidth ?? 1200) - 360, n)));
    setWidth(w);
    try {
      localStorage.setItem(WIDTH, String(w));
    } catch {
      // Private mode.
    }
  };
  return (
    <section className={`tdoc ${docs.large ? "large" : ""}`} aria-label={`File ${shown(nameOf(path))}`} style={{ width }} ref={box} {...kept}>
      <div
        className="tedge"
        role="separator"
        tabIndex={0}
        aria-label="Width of the file"
        aria-orientation="vertical"
        aria-valuenow={width}
        aria-valuemin={300}
        aria-valuemax={Math.max(width, innerWidth)}
        title="Drag to resize"
        onPointerDown={(e) => {
          if (e.button) return;
          e.preventDefault();
          const edge = e.currentTarget;
          const from = { x: e.clientX, w: box.current?.offsetWidth ?? width };
          edge.setPointerCapture(e.pointerId);
          const move = (m: PointerEvent) => box.current && (box.current.style.width = `${Math.max(300, from.w + from.x - m.clientX)}px`);
          const end = (m: PointerEvent) => {
            edge.removeEventListener("pointermove", move);
            edge.removeEventListener("pointerup", end);
            edge.removeEventListener("pointercancel", end);
            keep(from.w + from.x - m.clientX);
          };
          edge.addEventListener("pointermove", move);
          edge.addEventListener("pointerup", end);
          edge.addEventListener("pointercancel", end);
        }}
        onKeyDown={(e) => {
          const by = { ArrowLeft: 24, ArrowRight: -24 }[e.key];
          if (!by || e.ctrlKey || e.altKey || e.metaKey) return;
          e.preventDefault();
          e.stopPropagation();
          keep(width + by);
        }}
      />
      <div className="dtabs" role="group" aria-label="Open files">
        {docs.paths.map((p) => (
          <span key={p} className="dtab" data-on={p === path || undefined}>
            <button aria-current={p === path || undefined} title={shown(p)} onClick={() => openDoc(p)}>
              {shown(nameOf(p))}
            </button>
            <button className="dx" data-does={p === path ? "close_doc" : undefined} aria-label={`Close ${shown(nameOf(p))}`} title="Close (Ctrl+; then X)" onClick={() => closeDoc(p)}>
              <Icon name="x" />
            </button>
          </span>
        ))}
      </div>
      <div className="dhead">
        <small className="ell grow mut" title={shown(path)}>
          {shown(path.startsWith(`${cwd}/`) ? path.slice(cwd.length + 1) : shortPath(path))}
        </small>
        {change && change.what !== "deleted" && (
          <Segments<"changes" | "file">
            label="Show"
            value={as}
            options={[
              ["changes", "Changes"],
              ["file", "File"],
            ]}
            onChange={(v) => openDoc(path, v)}
          />
        )}
        {as === "file" && (kind === "markdown" || kind === "page") && (
          <button className="btn ghost" aria-pressed={source} onClick={() => setSource(!source)}>
            Source
          </button>
        )}
        <button className="btn ghost icon" data-does="mention" aria-label="Mention in the message" title="Mention in the message (Ctrl+; then @)" onClick={() => tellClaude(path, cwd)}>
          <Icon name="talk" />
        </button>
        {change?.what !== "deleted" && (
          <button className="btn ghost icon" aria-label={isIn(path, cwd) ? "Show among the files" : "Show on the Disk screen"} title={isIn(path, cwd) ? "Show among the files of this chat" : "Show in its folder on the Disk screen"} onClick={() => locate(pc, cwd, path)}>
            <Icon name="locate" />
          </button>
        )}
        {!phone && (
        <button className="btn ghost icon" data-does="grow" aria-label={docs.large ? "Beside the chat" : "Over the chat"} aria-pressed={docs.large} title="Over the chat, and back (Ctrl+; then Z)" onClick={growDoc}>
          <Icon name="zoom" />
        </button>
        )}
        {change?.what !== "deleted" && (
          <>
            <button className="btn ghost icon" aria-label="Open in the whole window" title="Open in the whole window" onClick={() => openFile(path)}>
              <Icon name="full" />
            </button>
            <a className="btn ghost icon" aria-label="Open in a new tab" title="Open in a new tab" href={tabAddress(pc, path)} target="_blank" rel="noopener" onClick={inTab}>
              <Icon name="newtab" />
            </a>
          </>
        )}
      </div>
      <div className="fvbody">
        {as === "changes" && change && git.is === "state" ? (
          <DiffView key={path} pc={pc} root={git.state.root} change={change} round={view.round} />
        ) : (
          <FileBody key={path} pc={pc} path={path} source={source} again={["text", "markdown"].includes(kind) || (kind === "page" && source) ? view.round : 0} open={(p) => openDoc(p, "file")} />
        )}
      </div>
    </section>
  );
}

const MOST_LINES = 4_000;
/** The text before and the text now each have their own comments that go on. A part starts anew. */
function paintedLines(lines: Line[], path: string): (Piece[] | null)[] | null {
  const l = languageOf(path);
  if (!l) return null;
  let [old, now] = [painter(l), painter(l)];
  return lines.map((x) => {
    if (x.kind === "part") {
      [old, now] = [painter(l), painter(l)];
      return null;
    }
    if (x.kind === "del") return old(x.text);
    if (x.kind === "same") old(x.text);
    return now(x.text);
  });
}
function DiffView({ pc, root, change, round }: { pc: string; root: string; change: Change; round: number }) {
  const [diff, setDiff] = useState<Diff | null>(null);
  const [problem, setProblem] = useState("");
  const load = async (stop: AbortSignal) => {
    try {
      const r = await hub.request(pc, { op: "git", do: "diff", folder: root, path: change.path, from: change.from });
      if (stop.aborted || r.is !== "diff") return;
      setProblem("");
      // The same text again must not draw everything anew.
      setDiff((d) => (d?.text === r.data.text ? d : r.data));
    } catch (e) {
      if (!stop.aborted) setProblem(sentence(e));
    }
  };
  useLoad(load, [pc, root, change.path, change.from], round);
  const lines = useMemo(() => linesOf(diff?.text ?? ""), [diff]);
  const colours = useMemo(() => paintedLines(lines.slice(0, MOST_LINES), change.path), [lines, change.path]);
  if (problem && !diff) return <p className="empty">{problem}</p>;
  if (!diff) return <p className="empty" role="status">Loading…</p>;
  if (diff.binary) return <p className="empty">This file has no text to compare.</p>;
  if (!lines.length) return <p className="empty">{change.from ? `Only renamed, from ${shown(change.from)}.` : "No line changed."}</p>;
  return (
    <div className="fvtext gdiff" tabIndex={0}>
      <div role="table" aria-label="Changed lines">
        {lines.slice(0, MOST_LINES).map((l, i) =>
          l.kind === "part" ? (
            <div className="gpart" role="row" key={i}>
              <span role="cell">{l.text || "⋯"}</span>
            </div>
          ) : (
            <div className={`gline ${l.kind}`} role="row" key={i}>
              <span className="num" role="cell">{l.old}</span>
              <span className="num" role="cell">{l.now}</span>
              <span role="cell" aria-label={l.kind === "add" ? "added" : l.kind === "del" ? "removed" : undefined}>
                {l.kind === "add" ? "+" : l.kind === "del" ? "−" : ""}
              </span>
              <code role="cell">{colours?.[i] ? <Pieces of={colours[i]} /> : l.text}</code>
            </div>
          ),
        )}
      </div>
      {(diff.cut || lines.length > MOST_LINES) && <p className="tnote">The rest is too long to show here.</p>}
    </div>
  );
}

// ------------------------------------------------------------ terminals below

const HEIGHT = "deskroost-dock-height";
const LOWEST = 120;

/** `whole`: on a phone it is all there is to see. */
export function DockBar({ pc, chat, chatPane, whole = false }: { pc: string; chat: string; chatPane: string | null; whole?: boolean }) {
  const key = `${pc} ${chat}`;
  const chosen = useApp((s) => s.docks[key]);
  const { tmux, chats } = usePcData();
  const box = useRef<HTMLElement>(null);
  const [height, setHeight] = useState(() => Number(localStorage.getItem(HEIGHT)) || 260);
  const all = dockedIn(tmux, chatPane, madeFor(key), claudesIn(chats));
  const dock = dockOf(chosen, all);
  const phone = useApp((s) => s.phone);
  const open = dock.open || whole;
  const kept = useKept(open ? shownIn(all, dock)?.pane : undefined, () => (open && all.length ? later(".tdock .xterm-helper-textarea") : !phone && toBox()));
  // After `exit` in the last one the panel closes, and does not come back by itself with the next.
  const some = all.length > 0;
  const had = useRef(some);
  useEffect(() => {
    if (had.current && !some && tmux) {
      if (whole) dispatchEvent(new CustomEvent("deskroost-part", { detail: "chat" }));
      setDock({ open: false, large: false, pane: null });
    }
    if (tmux) had.current = some;
  }, [some, !tmux]);
  if (!chatPane && !all.length) return null;
  const now = shownIn(all, dock);
  const w = now && windowsOf(tmux).find((x) => x.id === now.window);
  const pane = w?.panes.find((p) => p.id === now?.pane);
  const keep = (n: number) => {
    const h = Math.round(Math.max(LOWEST, Math.min((box.current?.parentElement?.clientHeight ?? 800) - 220, n)));
    setHeight(h);
    try {
      localStorage.setItem(HEIGHT, String(h));
    } catch {
      // Private mode.
    }
  };
  if (!dock.open && !whole)
    return (
      <button className="tdockbar" title="Terminals below the chat (Ctrl+; then H)" onClick={() => {
        if (!all.length) return void addDocked().then((made) => made && later(".tdock .xterm-helper-textarea"));
        setDock({ open: true });
        later(".tdock .xterm-helper-textarea");
      }}>
        <Icon name="term" />
        <b>Terminal</b>
        <span className="mut ell">{all.length ? all.map((d) => d.name).join(" · ") : "Open one in the folder of this chat"}</span>
        <span className="grow" />
        <kbd>H</kbd>
      </button>
    );
  return (
    <section className={`tdock ${dock.large || whole ? "large" : ""}`} aria-label="Terminals below" style={{ height }} ref={box} {...kept}>
      <div
        className="dedge"
        role="separator"
        tabIndex={0}
        aria-label="Height of the terminals"
        aria-orientation="horizontal"
        aria-valuenow={height}
        aria-valuemin={LOWEST}
        aria-valuemax={Math.max(height, innerHeight)}
        title="Drag to resize"
        onPointerDown={(e) => {
          if (e.button) return;
          e.preventDefault();
          const edge = e.currentTarget;
          const from = { y: e.clientY, h: box.current?.offsetHeight ?? height };
          edge.setPointerCapture(e.pointerId);
          const move = (m: PointerEvent) => box.current && (box.current.style.height = `${Math.max(LOWEST, from.h + from.y - m.clientY)}px`);
          const end = (m: PointerEvent) => {
            edge.removeEventListener("pointermove", move);
            edge.removeEventListener("pointerup", end);
            edge.removeEventListener("pointercancel", end);
            keep(from.h + from.y - m.clientY);
          };
          edge.addEventListener("pointermove", move);
          edge.addEventListener("pointerup", end);
          edge.addEventListener("pointercancel", end);
        }}
        onKeyDown={(e) => {
          const by = { ArrowUp: 24, ArrowDown: -24 }[e.key];
          if (!by || e.ctrlKey || e.altKey || e.metaKey) return;
          e.preventDefault();
          e.stopPropagation();
          keep(height + by);
        }}
      />
      <div className="dockhead">
        <div className="dtabs" role="group" aria-label="Terminals below">
          {all.map((d) => (
            <span key={d.pane} className="dtab" data-on={d === now || undefined}>
              <button aria-current={d === now || undefined} title={d.own ? "A tmux tab of its own" : "A split of the same tmux tab"} onClick={() => setDock({ pane: d.pane })}>
                {d.name}
              </button>
              {d.own && (
                <button className="dx" aria-label={`Close the terminal ${d.name}`} title="Close this terminal" onClick={() => void closeTab(d.window)}>
                  <Icon name="x" />
                </button>
              )}
            </span>
          ))}
        </div>
        <button className="btn ghost icon" data-does="dock_new" aria-label="New terminal below" title="New terminal below (Ctrl+; then S)" onClick={() => void addDocked()}>
          <Icon name="plus" />
        </button>
        <span className="grow" />
        {now && (
          <button className="btn ghost icon" aria-label="Open on the Terminal screen" title="Open on the Terminal screen" onClick={() => showPane(now.pane)}>
            <Icon name="term" />
          </button>
        )}
        {!whole && (
        <button className="btn ghost icon" aria-label="Larger" aria-pressed={dock.large} title="Larger, and back (Ctrl+; then Z)" onClick={() => setDock({ large: !dock.large })}>
          <Icon name="zoom" />
        </button>
        )}
        {!whole && (
        <button className="btn ghost icon" aria-label="Close the panel" title="Close the panel. The terminals go on (Ctrl+; then H)" onClick={() => setDock({ open: false })}>
          <Icon name="chevd" />
        </button>
        )}
      </div>
      {w && pane && now ? <DockedPane key={now.pane} pc={pc} w={w} pane={pane} own={now.own} /> : <p className="empty">No terminal is open here.</p>}
    </section>
  );
}
