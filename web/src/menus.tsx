// Everything that opens over a screen.

import { chordName } from "./chords";
import { GROUPS, shownKeys, TABLE } from "./command-keys";
import { fontsHere } from "./fonts";
import { HELP } from "./prefix";
import { Fragment, useEffect, useMemo, useRef, useState } from "react";
import { closeThisSplit, closeThisTab, newChat, newTab, openOverlay, SHORTCUTS, split, swapView, toggleRail, textBy, waitingOrSay, zoom } from "./keys";
import { reloadPage } from "./Install";
import { send } from "./powerParts";
import { nice } from "./chart";
import type { Limits, Sample } from "./proto";
import { Spark } from "./Spark";
import { drivePercent, fullest, limitNow, limitsInView, mainDrives, memPercent, memUsed, netSpeed, partName, swapPercent, useWarnings } from "./shell";
import {
  currentText,
  getState,
  go,
  PHONE_BAR,
  type Prefs,
  RECENT_MS,
  SCREENS,
  type Screen,
  selectPc,
  setLook,
  setState,
  setText,
  showPane,
  stepPane,
  stepPc,
  TERM_MAX,
  TERM_MIN,
  useApp,
  useCurrentPc,
  usePcData,
  waitingIn,
  terminalTabs,
} from "./state";
import { THEMES } from "./themes";
import { markOf, Avatar, bytes, chatName, Dialog, DialogHead, duration, folderName, Icon, level, MARK_TEXT, mbits, percent, focusFirst } from "./ui";

interface Opened {
  onClose(): void;
}
type Anchored = Opened & { at: HTMLElement };

/** Phone: everything the bottom bar has no room for. */
export function More({ onClose }: Opened) {
  const screen = useApp((s) => s.screen);
  const then = (run: () => void) => () => {
    onClose();
    run();
  };
  return (
    <Dialog kind="pop" label="More" onClose={onClose}>
      <DialogHead title="DeskRoost" onClose={onClose} />
      <div className="list" data-menu>
        {SCREENS.filter((s) => !PHONE_BAR.includes(s.id)).map((s) => (
          <button key={s.id} className="li" aria-current={s.id === screen} onClick={then(() => go(s.id))}>
            <Icon name={s.icon} />
            <span className="grow">{s.label}</span>
          </button>
        ))}
        <div className="msep" role="separator" />
        <button className="li" onClick={then(() => openOverlay("palette"))}>
          <Icon name="search" />
          <span className="grow">Search and commands</span>
        </button>
        <button className="li" onClick={then(() => openOverlay("cheat"))}>
          <Icon name="kbd" />
          <span className="grow">Shortcuts</span>
        </button>
        <button className="li" onClick={then(reloadPage)}>
          <Icon name="refresh" />
          <span className="grow">Reload the page</span>
        </button>
        <button className="li" onClick={then(() => setTimeout(() => openOverlay("install")))}>
          <Icon name="phone" />
          <span className="grow">Install as an app</span>
        </button>
      </div>
    </Dialog>
  );
}

/** Smaller and larger, for a size in px. */
function Size({ label, value, min, max, onChange }: { label: string; value: number; min: number; max: number; onChange(v: number): void }) {
  return (
    <div className="li">
      <span className="grow">{label}</span>
      <span className="step" role="group" aria-label={label}>
        <button className="btn ghost icon" aria-label={`${label}: smaller`} disabled={value <= min} onClick={() => onChange(value - 1)}>
          −
        </button>
        <b aria-live="polite">{value} px</b>
        <button className="btn ghost icon" aria-label={`${label}: larger`} disabled={value >= max} onClick={() => onChange(value + 1)}>
          +
        </button>
      </span>
    </div>
  );
}

function LookRows({ onTheme }: { onTheme(): void }) {
  const look = useApp((s) => s.look);
  const { term, font } = useApp((s) => currentText(s));
  const [here] = useState(fontsHere);
  return (
    <>
      <button className="li" onClick={onTheme} aria-haspopup="dialog">
        <Icon name="theme" />
        <span className="grow">Theme</span>
        <span className="fg2">{look.theme === "system" ? "Follow system" : THEMES.find((t) => t.id === look.theme)?.name}</span>
      </button>
      <Size label="Interface text" value={look.ui} min={13} max={19} onChange={(ui) => setLook({ ui })} />
      <Size label="Terminal text" value={term} min={TERM_MIN} max={TERM_MAX} onChange={(v) => setText({ term: v })} />
      <label className="li">
        <span className="grow">Terminal font</span>
        <select className="inp" value={font} onChange={(e) => setText({ font: e.target.value })}>
          <option value="">Standard</option>
          {(font && !here.includes(font) ? [font, ...here] : here).map((f) => (
            <option key={f}>{f}</option>
          ))}
        </select>
      </label>
    </>
  );
}

export function PcMenu({ at, onClose, onTheme }: Anchored & { onTheme(): void }) {
  const pcs = useApp((s) => s.pcs);
  const current = useApp((s) => s.pc);
  const data = useApp((s) => s.data);
  const openPrefs = (prefs: Prefs) => {
    setState({ prefs });
    go("settings");
    onClose();
  };
  return (
    <Dialog kind="pop" className="pcm" label="PCs, look and settings" anchor={at} onClose={onClose}>
      <DialogHead title="PCs" onClose={onClose} />
      <div className="list" data-menu>
        {pcs.map((pc, i) => {
          const chats = data[pc.id]?.chats;
          const waiting = waitingIn(chats).length;
          return (
            <button
              key={pc.id}
              className={`li pcrow ${pc.online ? "" : "off"}`}
              aria-current={pc.id === current}
              ref={pc.id === current ? focusFirst : undefined}
              onClick={() => {
                selectPc(pc.id);
                onClose();
              }}
            >
              <Avatar pc={pc} />
              <span className="two">
                <span>
                  <b>{pc.name}</b> <span className="fg2">{pc.os}</span>
                </span>
                <small>
                  {pc.online
                    ? "online"
                    : `offline${pc.last_seen ? ` · last seen ${duration(Date.now() - pc.last_seen)} ago` : ""}`}
                  {pc.online && chats && ` · ${chats.length} ${chats.length === 1 ? "chat" : "chats"}`}
                  {waiting > 0 && <b className="c-amber"> · {waiting} waiting</b>}
                </small>
              </span>
              {pc.id === current && <Icon name="check" className="c-blue" />}
              <kbd title={`Ctrl+Shift+G, then ${i + 1}`}>{i + 1}</kbd>
            </button>
          );
        })}
        <div className="msep" role="separator" />
        <button className="li" onClick={() => openPrefs("pcs")}>
          <Icon name="plus" />
          <span>Add or manage PCs</span>
        </button>
        <div className="msep" role="separator" />
        <LookRows onTheme={onTheme} />
        <div className="msep" role="separator" />
        <button className="li" onClick={() => openPrefs("bar")}>
          <Icon name="gauge" />
          <span>Customize top bar</span>
        </button>
        <button className="li" onClick={() => openPrefs("look")}>
          <Icon name="set" />
          <span>All settings</span>
        </button>
        <button className="li" onClick={() => {
            onClose();
            reloadPage();
          }}>
          <Icon name="refresh" />
          <span>Reload the page</span>
        </button>
        <button className="li" onClick={() => {
            onClose();
            setTimeout(() => openOverlay("install"));
          }}>
          <Icon name="phone" />
          <span>Install as an app</span>
        </button>
      </div>
      <p className="hint mhint">
        <kbd>Ctrl+Shift+←</kbd> <kbd>Ctrl+Shift+→</kbd> next PC
      </p>
    </Dialog>
  );
}

export function ThemeMenu({ at, onClose }: Anchored) {
  const theme = useApp((s) => s.look.theme);
  const all = [{ id: "system", name: "Follow system", kind: "light or dark with the device" }, ...THEMES];
  return (
    <Dialog kind="pop" label="Theme" anchor={at} onClose={onClose}>
      <DialogHead title="Theme" onClose={onClose} />
      <div className="list" data-menu>
        {all.map((t) => (
          <button key={t.id} className="li" aria-pressed={t.id === theme} onClick={() => setLook({ theme: t.id })}>
            <span className="tsw" data-tt={t.id === "system" ? undefined : t.id}>
              {t.id === "system" ? <Icon name="theme" /> : "#"}
            </span>
            <span className="two">
              <span>{t.name}</span>
              <small>{t.kind}</small>
            </span>
            {t.id === theme && <Icon name="check" className="c-blue" />}
          </button>
        ))}
      </div>
    </Dialog>
  );
}

const resets = (name: string, w: Limits["five_hour"]) =>
  limitNow(w) == null ? `${name}: no current reading` : `${name} resets in ${duration((w?.resets_at ?? 0) - Date.now())}`;

export function Vitals({ at, onClose }: Opened & { at?: HTMLElement }) {
  const { sample: s, recent } = usePcData();
  const pc = useCurrentPc();
  const limits = useApp(limitsInView);
  const disk = fullest(s);
  const { hot, full } = useWarnings(s);
  const hottest = hot[0];
  const open = (screen: Screen) => () => {
    go(screen);
    onClose();
  };
  /** The last minutes. Without `max` the graph is as high as the largest value. */
  const graph = (of: ((s: Sample) => number | null)[], max?: number) => {
    const lines = of.map((f) => recent.map((x) => ({ at: x.at, v: f(x) })));
    const to = recent.at(-1)?.at ?? 0;
    return <Spark lines={lines} from={to - RECENT_MS} to={to} max={max ?? nice(Math.max(1024, ...lines.flat().map((p) => p.v ?? 0)))} />;
  };
  const row = (name: string, value: string, small: string, screen: Screen, share?: number | null, limits?: [number, number], is?: "warn" | "crit", spark?: React.ReactNode) => {
    const l = is ?? level(share, ...(limits ?? []));
    const colour = `var(--${l === "crit" ? "red" : l === "warn" ? "amber" : "blue"})`;
    return (
      <button className="vrow" onClick={open(screen)}>
        <span className="fg2">{name}</span>
        <b className={`v ${l === "crit" ? "c-red" : l === "warn" ? "c-amber" : ""}`}>
          {value}
          {l && " !"}
        </b>
        {spark ? (
          <span className="vgraph" style={{ color: colour }}>
            {spark}
          </span>
        ) : (
          share != null && (
            <span className="bar">
              <i style={{ width: `${share}%`, background: colour }} />
            </span>
          )
        )}
        <small>{small}</small>
      </button>
    );
  };
  return (
    <Dialog kind="pop" label="Right now" anchor={at} onClose={onClose}>
      <DialogHead title={`${pc?.name ?? "PC"} right now`} onClose={onClose} />
      {s ? (
        <div className="vit" data-menu>
          {row(
            "CPU",
            percent(s.cpu_percent),
            [
              s.load1 != null && `load ${s.load1.toFixed(1)}`,
              s.cpu_temp_c != null && `${Math.round(s.cpu_temp_c)} °C`,
              `${s.cores_percent.length} threads`,
            ]
              .filter(Boolean)
              .join(" · "),
            "resources",
            s.cpu_percent,
            undefined,
            undefined,
            graph([(x) => x.cpu_percent], 100),
          )}
          {row(
            "RAM",
            `${bytes(memUsed(s))} of ${bytes(s.mem_total)}`,
            s.swap_total ? "" : "no swap",
            "resources",
            memPercent(s),
            undefined,
            undefined,
            graph([memPercent], 100),
          )}
          {s.swap_total > 0 && row("Swap", `${bytes(s.swap_used)} of ${bytes(s.swap_total)}`, "", "resources", swapPercent(s), [50, 80], undefined, graph([swapPercent], 100))}
          {hottest && row("Hottest", `${Math.round(hottest.value)} °C`, partName(hottest.name), "resources", undefined, undefined, hottest.crit ? "crit" : "warn")}
          {full.map((d) => d !== disk && <Fragment key={d.mount}>{row("Disk", percent(drivePercent(d)), `${d.mount}, ${bytes(d.available)} free`, "disk", drivePercent(d))}</Fragment>)}
          {disk &&
            row(
              "Disk",
              percent(drivePercent(disk)),
              mainDrives(s)
                .map((d) => `${d.mount === "/" ? "System" : "Home"} ${percent(drivePercent(d))}, ${bytes(d.available)} free`)
                .join(" · "),
              "resources",
              drivePercent(disk),
            )}
          {row(
            "Network",
            `↓ ${mbits(netSpeed(s, "rx_bps") ?? 0)} ↑ ${mbits(netSpeed(s, "tx_bps") ?? 0)} Mbit/s`,
            s.nets
              .filter((n) => n.up)
              .map((n) => n.name)
              .join(" · "),
            "resources",
            undefined,
            undefined,
            undefined,
            graph([(x) => netSpeed(x, "rx_bps"), (x) => netSpeed(x, "tx_bps")]),
          )}
          {limits &&
            row(
              "Claude limits",
              `5h ${percent(limitNow(limits.five_hour))} · week ${percent(limitNow(limits.seven_day))}`,
              `${resets("5-hour", limits.five_hour)} · ${resets("weekly", limits.seven_day)}`,
              "usage",
            )}
          <p className="vnote">The graphs show the last 5 minutes.</p>
        </div>
      ) : (
        <p className="empty">No readings yet.</p>
      )}
    </Dialog>
  );
}

interface Command {
  name: string;
  note?: string;
  keys?: string;
  run(): void;
}
function commands(): Command[] {
  const s = getState();
  const data = s.data[s.pc ?? ""];
  const tabs = terminalTabs().map((w, i): Command => {
    const pane = w.panes.find((p) => p.active) ?? w.panes[0];
    const chat = data?.chats?.find((c) => w.panes.some((p) => p.id === c.pane));
    return {
      name: `Go to tab ${i + 1}: ${w.name}`,
      note: chat ? `${chatName(chat)} · ${MARK_TEXT[markOf(chat)]}` : folderName(pane?.cwd ?? ""),
      keys: i < 9 ? `Ctrl+${i + 1}` : undefined,
      run: () => pane && showPane(pane.id),
    };
  });
  return [
    ...tabs,
    ...s.pcs.filter((p) => p.id !== s.pc).map((p) => ({ name: `Switch to ${p.name}`, note: p.online ? "" : "offline", run: () => selectPc(p.id) })),
    { name: "Reload the page", run: reloadPage },
    { name: "Install as an app", run: () => setTimeout(() => openOverlay("install")) },
    { name: "Search tabs", keys: "Ctrl+0", run: () => setTimeout(() => openOverlay("tabs")) },
    { name: "Next chat that waits for you", keys: "Alt+J", run: waitingOrSay },
    { name: "New chat in a folder", keys: "Alt+N", run: () => setTimeout(newChat) },
    { name: "Between a chat and its terminal", keys: "Ctrl+Shift+E", run: swapView },
    { name: "New tab in the same folder", keys: "Ctrl+Shift+T", run: () => void newTab() },
    { name: "Split side by side", keys: "Ctrl+Shift+Enter", run: () => void split(false) },
    { name: "Split below", keys: "Ctrl+Shift+\\", run: () => void split(true) },
    { name: "Close this split", keys: "Ctrl+Shift+W", run: closeThisSplit },
    { name: "Close this tab", keys: "Ctrl+Shift+Q", run: closeThisTab },
    { name: "Zoom one split", keys: "Ctrl+Shift+Z", run: zoom },
    { name: "Next split", keys: "Ctrl+O", run: () => stepPane(1) },
    { name: "Previous split", keys: "Ctrl+Q", run: () => stepPane(-1) },
    { name: "Next PC", keys: "Ctrl+Shift+→", run: () => stepPc(1) },
    ...[30, 60, 120].map((minutes) => ({
      name: `Keep awake for ${duration(minutes * 60_000)}`,
      run: () => void send({ do: "awake", keep: { mode: "minutes", minutes } }, "Keep awake is switched on"),
    })),
    {
      name: "Keep awake until I turn it off",
      run: () => void send({ do: "awake", keep: { mode: "forever" } }, "Keep awake is switched on"),
    },
    { name: "Turn off keep awake", run: () => void send({ do: "awake", keep: null }, "Keep awake is off") },
    ...SCREENS.map((x) => ({ name: `Open ${x.label}`, note: "screen", run: () => go(x.id) })),
    { name: "Larger terminal text", keys: "Ctrl+Shift+=", run: () => textBy(1) },
    { name: "Smaller terminal text", keys: "Ctrl+Shift+-", run: () => textBy(-1) },
    { name: "Normal terminal text size", keys: "Ctrl+Shift+0", run: () => textBy(0) },
    { name: "Collapse or widen the sidebar", keys: "Ctrl+Shift+B", run: toggleRail },
    ...THEMES.map((t) => ({ name: `Theme: ${t.name}`, note: t.kind, run: () => setLook({ theme: t.id }) })),
    { name: "Theme: follow system", run: () => setLook({ theme: "system" }) },
  ];
}

export function Palette({ onClose }: Opened) {
  const all = useMemo(commands, []);
  const [query, setQuery] = useState("");
  const [at, setAt] = useState(0);
  const list = useRef<HTMLDivElement>(null);
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  const found = all.filter((c) => words.every((w) => `${c.name} ${c.note ?? ""}`.toLowerCase().includes(w)));
  useEffect(() => {
    list.current?.children[at]?.scrollIntoView({ block: "nearest" });
  }, [at]);
  const run = (c: Command | undefined) => {
    if (!c) return;
    onClose();
    c.run();
  };
  return (
    <Dialog kind="pal" label="Commands" onClose={onClose}>
      <div className="palin">
        <Icon name="search" />
        <input
          autoFocus
          role="combobox"
          aria-expanded
          aria-controls="pall"
          aria-activedescendant={found[at] ? `cmd-${at}` : undefined}
          aria-label="Command"
          placeholder="Type a command or a tab name"
          autoComplete="off"
          value={query}
          onChange={(e) => {
            setQuery(e.target.value);
            setAt(0);
          }}
          onKeyDown={(e) => {
            if (e.key === "ArrowDown") setAt(Math.min(found.length - 1, at + 1));
            else if (e.key === "ArrowUp") setAt(Math.max(0, at - 1));
            else if (e.key === "Enter") run(found[at]);
            else return;
            e.preventDefault();
          }}
        />
        <button className="btn ghost icon only-p" aria-label="Close" onClick={onClose}>
          <Icon name="x" />
        </button>
      </div>
      <div className="pall" id="pall" role="listbox" ref={list}>
        {found.map((c, i) => (
          <button key={c.name + i} id={`cmd-${i}`} className="pali" role="option" aria-selected={i === at} tabIndex={-1} onClick={() => run(c)}>
            <span className="grow ell">{c.name}</span>
            {c.note && <small>{c.note}</small>}
            {c.keys && <kbd className="only-d">{c.keys}</kbd>}
          </button>
        ))}
        {!found.length && <div className="empty">No command matches.</div>}
      </div>
    </Dialog>
  );
}

export function Cheat({ onClose }: Opened) {
  const { labels, prefixes } = useApp((s) => s.look);
  return (
    <Dialog className="wide" label="Keyboard shortcuts" onClose={onClose}>
      <DialogHead title="Keyboard shortcuts" onClose={onClose} />
      <div className="db">
        <div className="cheat">
          {SHORTCUTS.map((s) => (
            <div key={s.keys}>
              <span>{s.what}</span>
              <span>
                {(s.keys === "Ctrl+;" ? labels.map(chordName) : s.keys.split(" / ")).map((k) => (
                  <kbd key={k}>{k}</kbd>
                ))}
              </span>
            </div>
          ))}
          <div>
            <span>Copy, paste in a terminal</span>
            <span>
              <kbd>Ctrl+Shift+C</kbd>
              <kbd>Ctrl+Shift+V</kbd>
            </span>
          </div>
        </div>
        <h3>Everywhere: {labels.map(chordName).join(" or ")}, then</h3>
        <div className="cheat">
          {GROUPS.flatMap((g) => TABLE.filter((r) => r.group === g)).map((r) => (
            <div key={`${r.does} ${shownKeys(r)}`}>
              <span>{[...new Set(Object.values(r.what))].join(" / ")}</span>
              <kbd>{shownKeys(r)}</kbd>
            </div>
          ))}
        </div>
        {prefixes.length > 0 && <h3>In a terminal: {prefixes.map(chordName).join(" or ")}, then</h3>}
        {prefixes.length > 0 &&
          HELP.map(([keys, what]) => (
            <div className="li" key={keys}>
              <span className="grow">{what}</span>
              <kbd>{keys}</kbd>
            </div>
          ))}
        <p className="note">
          <Icon name="help" />
          <span>
            Every other key goes to the terminal. In a normal browser tab Chrome keeps Ctrl+1–9, Ctrl+Q and Ctrl+Shift+T
            for itself, and Ctrl+Shift+W closes the whole window. They work when DeskRoost is installed as an app.
            <kbd>{chordName(labels[0] ?? "")}</kbd> and then a number opens that chat everywhere.
          </span>
        </p>
      </div>
    </Dialog>
  );
}

/** One key after Ctrl+Shift+G: a letter for a screen, a number for a PC. */
export function GoTo({ onClose }: Opened) {
  const pcs = useApp((s) => s.pcs);
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (["Control", "Shift", "Alt", "Meta"].includes(e.key)) return;
      // The shortcut that opened this closes it as well.
      if (e.ctrlKey || e.altKey) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      const screen = SCREENS.find((s) => s.key === e.key.toUpperCase());
      const pc = pcs[Number(e.key) - 1];
      if (screen) go(screen.id);
      else if (pc) selectPc(pc.id);
      onClose();
    };
    const away = () => onClose();
    addEventListener("keydown", key, true);
    addEventListener("pointerdown", away, true);
    return () => {
      removeEventListener("keydown", key, true);
      removeEventListener("pointerdown", away, true);
    };
  });
  return (
    <div id="gohint" role="status">
      <b>Go to</b> <span>press a letter for a screen</span>{" "}
      {pcs.map((p, i) => (
        <span key={p.id}>
          <kbd>{i + 1}</kbd> {p.name}{" "}
        </span>
      ))}
      <kbd>S</kbd> Settings <kbd>Esc</kbd>
    </div>
  );
}
