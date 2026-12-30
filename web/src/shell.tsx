// The frame around every screen: top bar, sidebar or bottom bar, status bar.

import { useEffect, useRef } from "react";
import { address } from "./address";
import type { Menu } from "./App";
import { chordName } from "./chords";
import { openOverlay, toggleRail, waitingOrSay } from "./keys";
import { ShortMemory } from "./naps";
import { AwakeChip } from "./powerParts";
import type { DriveSample, Limits, Sample } from "./proto";
import { currentPane, go, PHONE_BAR, SCREENS, type State, useApp, useCurrentPc, usePcData, waitingIn, windowsOf } from "./state";
import { Avatar, Icon, StateMark } from "./ui";
import { PhoneItems, TopItems } from "./TopItems";
import { isAsleep } from "./sleep";
import { fullPercent, tooFull, tooHot } from "./warnings";

/** Loopback and similar never show up here; a PC's speed is the sum of its real links. */
export const netSpeed = (s: Sample | null, way: "rx_bps" | "tx_bps") =>
  s?.nets.filter((n) => n.kind === "wifi" || n.kind === "ethernet").reduce((sum, n) => sum + (n[way] ?? 0), 0) ?? null;
export const memUsed = (s: Sample) => s.mem_total - s.mem_available;
export const memPercent = (s: Sample | null) => (s?.mem_total ? (memUsed(s) / s.mem_total) * 100 : null);
export const swapPercent = (s: Sample | null) => (s?.swap_total ? (s.swap_used / s.swap_total) * 100 : null);
export const drivePercent = fullPercent;
/** `Processor` is what it says on the parts list, `CPU` what the bar calls it. */
export const partName = (sensor: string) => (sensor === "Processor" ? "CPU" : sensor.replace(/ \(.*\)|,.*/, ""));
export function useWarnings(sample: Sample | null, fullAt?: number) {
  const hotAt = useApp((s) => s.look.bar.items.find((i) => i.id === "temp")?.at);
  const pc = useApp((s) => s.pc);
  const before = useRef<{ pc: string | null; hot: Set<string> }>({ pc: null, hot: new Set() });
  const hot = tooHot(sample?.temps ?? [], before.current.pc === pc ? before.current.hot : new Set(), hotAt);
  useEffect(() => {
    before.current = { pc, hot: new Set(hot.map((t) => t.name)) };
  });
  return { hot, full: tooFull(mainDrives(sample), fullAt) };
}
/** The drives of the system and the home folder. Others are on the Disk and Resources screens. */
export const mainDrives = (s: Sample | null) => s?.drives.filter((d) => d.mount === "/" || /^\/(var\/)?home(\/|$)/.test(d.mount)) ?? [];
export const fullest = (s: Sample | null) =>
  mainDrives(s).reduce<DriveSample | null>((a, d) => (a && drivePercent(a) >= drivePercent(d) ? a : d), null);

/** Limits of the account of the chat in view, else the one reported last. */
export function limitsInView(s: State): Limits | null {
  const data = s.pc ? s.data[s.pc] : undefined;
  const pane = currentPane(s);
  const open = s.screen === "chats" && s.chat ? data?.chats?.find((c) => c.id === s.chat) : undefined;
  const profile = (open ?? data?.chats?.find((c) => c.pane === pane))?.profile;
  const all = data?.limits ?? [];
  return (
    all.find((l) => l.profile === profile) ??
    all.reduce<Limits | null>((a, l) => (a && a.updated_at >= l.updated_at ? a : l), null)
  );
}
/** A window that was reset since the report says nothing about now. */
export const limitNow = (w: Limits["five_hour"] | undefined) =>
  w && w.resets_at > Date.now() ? w.used_percent : null;
/** When that is, as a clock shows it. */
export const resetTime = (w: Limits["five_hour"] | undefined) =>
  w && limitNow(w) != null ? new Date(w.resets_at).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" }) : null;

export function TopBar({ open }: { open(m: Menu): void }) {
  const phone = useApp((s) => s.phone);
  const pc = useCurrentPc();
  const screen = useApp((s) => s.screen);
  const link = useApp((s) => s.link);
  const waiting = waitingIn(usePcData().chats).length;
  const elsewhere = useApp((s) =>
    s.pcs.reduce((n, p) => (p.id === s.pc ? n : n + waitingIn(s.data[p.id]?.chats).length), 0),
  );
  const vitals = (e: React.MouseEvent<HTMLElement>) => open({ kind: "vitals", at: e.currentTarget });
  return (
    <header id="top">
      {phone ? (
        <>
          <div className="ptitle ell">
            {link === "offline" ? (
              <span className="c-amber" role="status">
                Reconnecting…
              </span>
            ) : screen === "terminal" ? (
              (pc?.name ?? "DeskRoost")
            ) : (
              SCREENS.find((s) => s.id === screen)?.label
            )}
          </div>
          <PhoneItems onClick={vitals} />
        </>
      ) : (
        <>
          <div className="brand">
            <span className="bn">
              Desk<i>Roost</i>
            </span>
          </div>
          <TopItems onClick={vitals} />
        </>
      )}
      <div className="topr">
        <ShortMemory />
        <AwakeChip />
        {waiting > 0 && (
          <button data-does="waiting" className="btn wait" onClick={waitingOrSay} title="Next chat that waits for you (Alt+J)">
            <StateMark state="waiting" label={false} />
            <span>
              {waiting}
              <span className="only-d"> waiting</span>
            </span>
            <kbd className="only-d">Alt+J</kbd>
          </button>
        )}
        <button
          className={`btn ghost ${phone ? "icon" : ""}`}
          aria-label="Commands"
          title="Commands (Ctrl+Shift+P)"
          data-does="commands"
          onClick={() => openOverlay("palette")}
        >
          <Icon name="search" />
          {!phone && <span className="cmdl">Commands</span>}
          {!phone && <kbd className="cmdk">Ctrl+Shift+P</kbd>}
        </button>
        {pc && (
          <button
            className="pcbtn"
            aria-haspopup="dialog"
            aria-label={`Current PC ${pc.name}, ${pc.online ? "online" : "offline"}. ${elsewhere ? `${elsewhere} waiting on another PC. ` : ""}PCs, look and settings`}
            title="PCs, look and settings · next PC with Ctrl+Shift+→"
            onClick={(e) => open({ kind: "pcs", at: e.currentTarget })}
          >
            <Avatar pc={pc} />
            <b className="pcn">{pc.name}</b>
            {elsewhere > 0 && <span className="cnt">{elsewhere}</span>}
            <Icon name="chevd" className="mut" />
          </button>
        )}
      </div>
    </header>
  );
}

export function Navigation({ letters, open }: { letters: boolean; open(menu: Menu): void }) {
  const { screen, phone } = { screen: useApp((s) => s.screen), phone: useApp((s) => s.phone) };
  const pc = useCurrentPc();
  const waiting = waitingIn(usePcData().chats).length;
  const item = (s: (typeof SCREENS)[number]) => (
    // A real link, so that Ctrl+click and the middle button open a new browser tab.
    <a
      key={s.id}
      className="rbtn"
      href={address(pc?.name, s.id)}
      draggable={false}
      data-key={phone ? undefined : s.key}
      aria-current={screen === s.id ? "page" : undefined}
      aria-label={s.label}
      title={phone ? undefined : `${s.label} · Ctrl+Shift+G, then ${s.key}`}
      onClick={(e) => {
        if (e.ctrlKey || e.metaKey || e.shiftKey) return;
        e.preventDefault();
        go(s.id);
      }}
    >
      <Icon name={s.icon} />
      <span className="lbl">{s.label}</span>
      {s.id === "chats" && waiting > 0 && <span className="cnt">{waiting}</span>}
      {!phone && (
        <kbd className="gk" aria-hidden="true">
          {s.key}
        </kbd>
      )}
    </a>
  );
  if (phone) {
    return (
      <nav id="rail" aria-label="Screens">
        {SCREENS.filter((s) => PHONE_BAR.includes(s.id)).map(item)}
        <button
          className="rbtn"
          aria-current={PHONE_BAR.includes(screen) ? undefined : "page"}
          aria-haspopup="dialog"
          onClick={(e) => open({ kind: "more", at: e.currentTarget })}
        >
          <Icon name="more" />
          <span className="lbl">More</span>
        </button>
      </nav>
    );
  }
  return (
    <nav id="rail" aria-label="Screens" className={letters ? "letters" : ""}>
      {/* Settings are in the menu of the PC, at the top right. */}
      {SCREENS.filter((s) => s.id !== "settings").map(item)}
      <div className="grow" />
      <button className="rbtn" aria-label="Collapse or widen the sidebar" title="Collapse or widen · Ctrl+Shift+B" onClick={toggleRail}>
        <Icon name="side" />
        <span className="lbl">Collapse</span>
      </button>
    </nav>
  );
}
export function StatusBar() {
  const pc = useCurrentPc();
  const link = useApp((s) => s.link);
  const { chats, tmux } = usePcData();
  const tabs = windowsOf(tmux).length;
  const waiting = waitingIn(chats).length;
  const asleep = chats?.filter(isAsleep).length ?? 0;
  return (
    <footer id="status">
      {link === "offline" ? (
        <span className="c-amber" role="status">
          Connection to the hub lost, trying again…
        </span>
      ) : (
        pc && (
          <span>
            <StateMark state={pc.online ? "ok" : "off"} /> <b>{pc.name}</b> {pc.os}
            {pc.online ? "" : " · offline"}
          </span>
        )
      )}
      <span className="sep" aria-hidden="true" />
      <span>
        {tabs} {tabs === 1 ? "tab" : "tabs"} · {chats?.length ?? 0} {chats?.length === 1 ? "chat" : "chats"}
        {asleep > 0 && `, ${asleep} asleep`}
        {waiting > 0 && (
          <>
            {" "}
            · <b>{waiting}</b> waiting
          </>
        )}
      </span>
      <span className="grow" />
      <button onClick={() => openOverlay("cheat")}>
        All keys <kbd>{chordName(useApp((s) => s.look.labels[0]) ?? "")}</kbd> Shortcuts <kbd>Ctrl+Shift+/</kbd>
      </button>
    </footer>
  );
}
