import { type FormEvent, type ReactNode, useEffect, useRef, useState } from "react";
import { crumbs, type Entry, items, join, nameOf, parentOf, type OnClash, shown, type Sizes, sorted, stemLength } from "../../files";
import { ask, listAll, sentence } from "../../files-api";
import type { PcId } from "../../proto";
import { bytes, Dialog, DialogHead, Icon, focusFirst } from "../../ui";
import type { Point } from "./browse-list";

export interface Action {
  icon: string;
  text: string;
  danger?: boolean;
  run(): void;
}
export function Menu({ title, at, actions, onClose }: { title: string; at: Point; actions: Action[]; onClose(): void }) {
  // `Dialog` puts itself below this box. A menu near an edge must stay inside the window.
  const [anchor] = useState(() => {
    const height = actions.length * 40 + 20;
    const box = new DOMRect(at.x, Math.max(0, Math.min(at.y, innerHeight - height)) - 6, 0, 0);
    return { getBoundingClientRect: () => box } as HTMLElement;
  });
  return (
    <Dialog label={title} kind="pop" className="ctx" anchor={anchor} onClose={onClose}>
      <div className="only-p">
        <DialogHead title={title} onClose={onClose} />
      </div>
      <div className="list" data-menu>
        {actions.map((a) => (
          <button
            key={a.text}
            className={`li ${a.danger ? "c-red" : ""}`}
            onClick={() => {
              onClose();
              a.run();
            }}
          >
            <Icon name={a.icon} className={a.danger ? "" : "mut"} />
            <span>{a.text}</span>
          </button>
        ))}
      </div>
    </Dialog>
  );
}

/** Asks for a name. `save` rejects with the reason when it cannot be used. */
export function NameDialog(p: { title: string; label: string; button: string; name: string; folder: boolean; save(name: string): Promise<void>; onClose(): void }) {
  const [name, setName] = useState(p.name);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => {
    // After the dialog has opened and moved the focus.
    const t = setTimeout(() => {
      input.current?.focus();
      input.current?.setSelectionRange(0, stemLength(p.name, p.folder));
    });
    return () => clearTimeout(t);
  }, []);
  const wrong = name.includes("/") ? "A name cannot contain “/”." : name === "." || name === ".." ? "This name is reserved." : null;
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (wrong || !name) return;
    if (name === p.name && p.button === "Rename") return p.onClose();
    setBusy(true);
    p.save(name).then(p.onClose, (x: unknown) => {
      setError(sentence(x));
      setBusy(false);
      input.current?.focus();
    });
  };
  return (
    <Dialog label={p.title} onClose={p.onClose}>
      <DialogHead title={p.title} onClose={p.onClose} />
      <form onSubmit={submit}>
        <div className="db">
          <label className="frm">
            <span>{p.label}</span>
            <input ref={input} className="inp" value={name} autoComplete="off" spellCheck={false} onChange={(e) => (setName(e.target.value), setError(null))} />
          </label>
          {(wrong ?? error) && (
            <div className="note err" role="alert">
              {wrong ?? error}
            </div>
          )}
        </div>
        <div className="df">
          <button type="button" className="btn" onClick={p.onClose}>
            Cancel
          </button>
          <button className="btn pri" disabled={!name || !!wrong || busy}>
            {p.button}
          </button>
        </div>
      </form>
    </Dialog>
  );
}

const NAMED = 5;
export function DeleteDialog(p: { pc: PcId; pcName: string; folder: string; chosen: Entry[]; trash: boolean; start(permanent: boolean): void; onClose(): void }) {
  const [permanent, setPermanent] = useState(p.trash);
  const [sizes, setSizes] = useState<Sizes | null | "failed">(null);
  const n = p.chosen.length;
  useEffect(() => {
    let here = true;
    ask(p.pc, { do: "measure", paths: p.chosen.map((e) => join(p.folder, e.name)) }, "sizes").then(
      (s) => here && setSizes(s ?? "failed"),
      () => here && setSizes("failed"),
    );
    return () => {
      here = false;
    };
  }, []);
  const known = sizes === "failed" ? null : sizes;
  const total = known?.each.reduce<number>((sum, x) => sum + (x ?? 0), 0);
  const size = sizes === null ? "counting the size…" : total === undefined ? "size not known" : `${known?.complete ? "" : "more than "}${bytes(total)}`;
  return (
    <Dialog label="Delete" onClose={p.onClose}>
      <DialogHead title={n === 1 ? `Delete “${shown(nameOf(p.chosen[0]?.name ?? ""))}”?` : `Delete ${items(n)}?`} onClose={p.onClose} />
      <div className="db">
        <p>
          <b>{size}</b> in <bdi>{shown(p.folder)}</bdi> on <b>{p.pcName}</b>.
        </p>
        <div className="brnames">
          {p.chosen.slice(0, NAMED).map((e, i) => (
            <div key={e.name}>
              <Icon name={e.kind === "folder" ? "folder" : "file"} className="mut" />
              <bdi className="grow ell">{shown(e.name)}</bdi>
              <span className="num fg2">{e.link !== undefined ? "link only" : known?.each[i] != null ? bytes(known.each[i] ?? 0) : ""}</span>
            </div>
          ))}
          {n > NAMED && <div className="mut">and {(n - NAMED).toLocaleString("en")} more</div>}
        </div>
        <label className="row brtick">
          <input type="checkbox" className="chk" checked={permanent} disabled={p.trash} onChange={(e) => setPermanent(e.target.checked)} />
          <span>Delete permanently (skip the trash)</span>
        </label>
        <div className={`note ${permanent ? "warn" : ""}`}>
          <Icon name={permanent ? "warn" : "trash"} />
          <span>
            {p.trash
              ? "This is the trash. Deleting here cannot be undone."
              : permanent
                ? "This cannot be undone."
                : `${n === 1 ? "It goes" : "They go"} to the trash on ${p.pcName}. The file manager there can restore ${n === 1 ? "it" : "them"}. Space is freed when the trash is emptied.`}
          </span>
        </div>
      </div>
      <div className="df">
        <button className="btn" ref={focusFirst} onClick={p.onClose}>
          Cancel
        </button>
        <button
          className="btn dan fill"
          onClick={() => {
            p.onClose();
            p.start(permanent);
          }}
        >
          {permanent ? "Delete permanently" : "Move to trash"}
        </button>
      </div>
    </Dialog>
  );
}

/** Picks the folder for a copy or move. */
export function TargetDialog(p: { pc: PcId; move: boolean; chosen: Entry[]; from: string; home: string | null; places: { name: string; path: string }[]; start(to: string): void; onClose(): void }) {
  const [at, setAt] = useState(p.from);
  const [folders, setFolders] = useState<Entry[] | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [writable, setWritable] = useState(false);
  const verb = p.move ? "Move" : "Copy";
  useEffect(() => {
    let here = true;
    setFolders(null);
    setProblem(null);
    listAll(p.pc, at, () => {}, () => here).then(
      (f) => {
        if (!here || !f) return;
        setFolders(sorted(f.entries.filter((e) => e.kind === "folder"), { key: "name", down: false }));
        setWritable(f.writable);
      },
      (e: unknown) => here && setProblem(sentence(e)),
    );
    return () => {
      here = false;
    };
  }, [at]);
  const inside = p.chosen.find((e) => e.kind === "folder" && e.link === undefined && `${at}/`.startsWith(`${join(p.from, e.name)}/`));
  const why = inside
    ? `“${shown(nameOf(inside.name))}” cannot be put into itself.`
    : p.move && p.chosen.every((e) => parentOf(join(p.from, e.name)) === at)
      ? `${p.chosen.length === 1 ? "It is" : "They are"} already in this folder. Choose another one.`
      : folders && !writable
        ? "You may not write to this folder."
        : null;
  const all = crumbs(at, p.home);
  return (
    <Dialog label={`${verb} to`} onClose={p.onClose}>
      <DialogHead title={p.chosen.length === 1 ? `${verb} “${shown(nameOf(p.chosen[0]?.name ?? ""))}” to` : `${verb} ${items(p.chosen.length)} to`} onClose={p.onClose} />
      <div className="brplaces">
        {p.places.map((x) => (
          <button key={x.path} className="btn sm" aria-pressed={x.path === at} onClick={() => setAt(x.path)}>
            {x.name}
          </button>
        ))}
      </div>
      <div className="brpath">
        <button className="btn ghost icon" aria-label="Up one folder" disabled={at === "/"} onClick={() => setAt(parentOf(at))}>
          <Icon name="back" />
        </button>
        <b className="ell">
          <bdi>{all.map((c) => c.name).join(" › ")}</bdi>
        </b>
      </div>
      <div className="list brfolders" data-menu>
        {problem ? (
          <div className="note err">{problem}</div>
        ) : !folders ? (
          <div className="skel" />
        ) : folders.length ? (
          // More than this is quicker to find on the main list.
          folders.slice(0, 500).map((e) => (
            <button key={e.name} className="li" onClick={() => setAt(join(at, e.name))}>
              <Icon name="folder" className="c-blue" />
              <bdi className="ell grow">{shown(e.name)}</bdi>
              <Icon name="chevr" className="mut" />
            </button>
          ))
        ) : (
          <div className="empty">No folders in here.</div>
        )}
        {folders && folders.length > 500 && <div className="empty">Only the first 500 folders are shown.</div>}
      </div>
      <div className="df">
        {why && <span className="hint grow">{why}</span>}
        <button className="btn" onClick={p.onClose}>
          Cancel
        </button>
        <button
          className="btn pri"
          disabled={!folders || !!why}
          onClick={() => {
            p.onClose();
            p.start(at);
          }}
        >
          {verb} here
        </button>
      </div>
    </Dialog>
  );
}

export interface Clash {
  id: string;
  name: string;
  to: string;
  folder: boolean;
  onlyBeside: boolean;
  more: boolean;
  answer(clash: OnClash, all: boolean): void;
}
export function ClashDialog({ clash, onClose }: { clash: Clash; onClose(): void }) {
  const [all, setAll] = useState(false);
  const button = (choice: OnClash, text: string, cls = ""): ReactNode => (
    <button className={`btn ${cls}`} onClick={() => clash.answer(choice, all)}>
      {text}
    </button>
  );
  const name = shown(clash.name);
  return (
    <Dialog label="Name is taken" onClose={onClose}>
      <DialogHead title={`“${name}” is already there`} onClose={onClose} />
      <div className="db">
        <p>
          <bdi>{shown(clash.to)}</bdi> already has a {clash.folder ? "folder" : "file"} with this name.
        </p>
        <p className="hint">
          {clash.onlyBeside
            ? "It is the same item, or it holds the item, so it cannot be replaced."
            : `Replace moves the ${clash.folder ? "whole folder" : "file"} that is there to the trash. Keep both gives the new one a number.`}
        </p>
        {clash.more && (
          <label className="row brtick">
            <input type="checkbox" className="chk" checked={all} onChange={(e) => setAll(e.target.checked)} />
            <span>Do the same for all further items</span>
          </label>
        )}
      </div>
      <div className="df">
        {button("skip", "Skip")}
        {!clash.onlyBeside && button("replace", "Replace")}
        {button("keep_both", "Keep both", "pri")}
      </div>
    </Dialog>
  );
}
