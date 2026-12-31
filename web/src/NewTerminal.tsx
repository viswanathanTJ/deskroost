// What to open on the terminal screen, and where: from the arrow next to +, or when nothing is open.

import { useEffect, useRef, useState } from "react";
import { nameOf, shown } from "./files";
import { listAll } from "./files-api";
import { type Kind, openTerminal, type Where } from "./keys";
import { WhichFolder } from "./NewChat";
import { currentPane, currentWindow, hub, useApp } from "./state";
import { Dialog, DialogHead, focusFirst } from "./ui";

const KINDS: { kind: Kind; name: string; about: string; key: string; mark: string }[] = [
  { kind: "normal", name: "Normal terminal", about: "Your shell without tmux. It ends when DeskRoost restarts.", key: "T", mark: "SH" },
  { kind: "tmux", name: "tmux window", about: "In the session you are in. Also there over ssh.", key: "W", mark: "TM" },
  { kind: "session", name: "New tmux session", about: "A separate group of windows.", key: "S", mark: "TM" },
  { kind: "claude", name: "Claude chat", about: "Claude in a tmux window. Opens in the view you are in.", key: "C", mark: "AI" },
];
const MOST = 4;

function useFolders() {
  const pc = useApp((s) => s.pc) ?? "";
  const [recent, setRecent] = useState<string[]>([]);
  const [home, setHome] = useState<string | null>(null);
  useEffect(() => {
    let here = true;
    hub.request(pc, { op: "talk", do: "folders" }).then((r) => here && r.is === "folders" && setRecent(r.data.map((f) => f.path)), () => {});
    listAll(pc, null, () => {}, () => here).then((f) => here && f && setHome(f.path), () => {});
    return () => {
      here = false;
    };
  }, [pc]);
  // As it was when this opened, also when the shell moves on meanwhile.
  const [now] = useState(() => currentWindow()?.panes.find((p) => p.id === currentPane())?.cwd ?? null);
  const list: { where: Where; name: string; title: string }[] = [
    ...(now === null ? [] : [{ where: null, name: now === home ? "~" : shown(nameOf(now) || "/"), title: `Where the current tab is: ${now}` }]),
    ...recent.filter((f) => f !== now && f !== home).slice(0, MOST).map((f) => ({ where: f, name: shown(nameOf(f) || "/"), title: f })),
    ...(now !== null && now === home ? [] : [{ where: "", name: "~", title: "Home folder" }]),
  ];
  return list;
}

/** Folders, then what to open there. */
function Choice({ done }: { done(): void }) {
  const folders = useFolders();
  const [chosen, setChosen] = useState<Where>(() => folders[0]?.where ?? null);
  const [other, setOther] = useState(false);
  const open = (kind: Kind) => {
    done();
    void openTerminal(kind, chosen);
  };
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (e.ctrlKey || e.altKey || e.metaKey || e.isComposing || other) return;
      // On the empty screen another dialog may lie on top, or a field may have the keyboard.
      const top = document.querySelector("dialog[open]");
      if ((top && !top.contains(box.current)) || (e.target instanceof Element && e.target.matches("input,textarea,select"))) return;
      const hit = KINDS.find((k) => k.key === e.key.toUpperCase());
      if (!hit) return;
      e.preventDefault();
      open(hit.kind);
    };
    addEventListener("keydown", key);
    return () => removeEventListener("keydown", key);
  });
  const known = folders.some((f) => f.where === chosen);
  return (
    <div className="nterm" ref={box}>
      <div className="nfold" role="group" aria-label="Folder">
        {folders.map((f) => (
          <button key={f.where ?? "\n"} aria-pressed={f.where === chosen} title={f.title} onClick={() => setChosen(f.where)}>
            {f.name}
          </button>
        ))}
        {!known && !!chosen && (
          <button aria-pressed title={chosen} onClick={() => setOther(true)}>
            {shown(nameOf(chosen) || "/")}
          </button>
        )}
        <button aria-haspopup="dialog" onClick={() => setOther(true)}>
          Other…
        </button>
      </div>
      <div className="list nkinds" data-menu>
        {KINDS.map((k, i) => (
          <button className="li" key={k.kind} ref={i ? undefined : focusFirst} onClick={() => open(k.kind)}>
            <i className={`kmark ${k.kind}`} aria-hidden="true">
              {k.mark}
            </i>
            <span className="two">
              <b>{k.name}</b>
              <small>{k.about}</small>
            </span>
            <kbd className="only-d">{k.key}</kbd>
          </button>
        ))}
      </div>
      {other && (
        <WhichFolder
          title="New terminal"
          onClose={() => setOther(false)}
          choose={(f) => {
            setChosen(f);
            setOther(false);
          }}
        />
      )}
    </div>
  );
}

export function NewTerminal({ onClose }: { onClose(): void }) {
  return (
    <Dialog kind="pop" className="ntd" label="New terminal" anchor={document.getElementById("newterm")} onClose={onClose}>
      <DialogHead title="Open in" onClose={onClose} />
      <Choice done={onClose} />
    </Dialog>
  );
}
export function StartTerminal() {
  return (
    <div className="nstart">
      <h2>Open a terminal</h2>
      <Choice done={() => {}} />
    </div>
  );
}
