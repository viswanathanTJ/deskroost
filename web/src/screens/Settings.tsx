import { type SubmitEvent, useCallback, useEffect, useState } from "react";
import { api } from "../hub";
import type { Millis, PcInfo } from "../proto";
import { fontsHere, fontStack, hasFont } from "../fonts";
import { recordKey } from "../keys";
import { chordName } from "../chords";
import { checkSession, currentText, type Look, type Prefs, setLook, setState, setOwnText, setText, useApp, useCurrentPc, TERM_MAX, TERM_MIN } from "../state";
import { SleepSettings } from "../naps";
import { BarSettings } from "./BarSettings";
import { THEMES } from "../themes";
import { Avatar, Dialog, DialogHead, duration, Icon, Segments, Switch, toast, focusFirst } from "../ui";

const PARTS: [Prefs, string][] = [
  ["look", "Look"],
  ["bar", "Top bar"],
  ["sleep", "Sleep"],
  ["pcs", "PCs"],
  ["login", "Login"],
];

export function Settings() {
  const prefs = useApp((s) => s.prefs);
  return (
    <div className="scr">
      <div className="shead only-d">
        <h1>Settings</h1>
      </div>
      <div className="sbody settings">
        <div className="sec parts">
          <Segments label="Part of the settings" value={prefs} options={PARTS} onChange={(p) => setState({ prefs: p })} />
        </div>
        {prefs === "look" ? <Appearance /> : prefs === "bar" ? <BarSettings /> : prefs === "sleep" ? <SleepSettings /> : prefs === "pcs" ? <Pcs /> : <Account />}
      </div>
    </div>
  );
}

interface Pending {
  name: string;
  os: string;
  address: string;
  first_seen: Millis;
}
interface Replacement {
  pc: string;
  at: Millis;
  old_address: string;
  new_address: string;
}
const says = (r: { status: number; body: unknown }, known: Record<string, string>) => {
  const code = (r.body as { error?: string } | null)?.error ?? "";
  return known[code] ?? `The hub said no: ${code || r.status}`;
};

function Pcs() {
  const pcs = useApp((s) => s.pcs);
  const [pending, setPending] = useState<Pending[]>([]);
  const [moves, setMoves] = useState<Replacement[]>([]);
  const [ask, setAsk] = useState<{ kind: "rename" | "remove"; pc: PcInfo } | null>(null);
  const load = useCallback(async () => {
    try {
      setPending((await api<Pending[]>("/api/pcs/pending")).body ?? []);
      setMoves((await api<Replacement[]>("/api/pcs/replacements")).body ?? []);
    } catch {
      // Offline. The next round asks again.
    }
  }, []);
  useEffect(() => {
    void load();
    const timer = setInterval(() => void load(), 5000);
    return () => clearInterval(timer);
  }, [load, pcs]);

  async function approve(e: SubmitEvent<HTMLFormElement>) {
    e.preventDefault();
    const form = e.currentTarget;
    const code = String(new FormData(form).get("code")).trim();
    const r = await api<PcInfo>("/api/pcs/approve", { code });
    if (r.status === 200) {
      form.reset();
      toast(`${r.body?.name} was added`, "ok");
      void load();
    } else if (r.status === 429) toast(`Too many wrong codes. Wait ${r.retryAfter ?? 20} seconds.`, "err");
    else toast(says(r, { not_found: "No waiting PC shows that code." }), "err");
  }
  return (
    <section className="sec">
      <h2>PCs</h2>
      <div className="list rows">
        {pcs.map((pc) => {
          const moved = moves.find((m) => m.pc === pc.id);
          return (
            <div className="li" key={pc.id}>
              <Avatar pc={pc} />
              <span className="two">
                <span>
                  <b>{pc.name}</b> <span className="fg2">{pc.os}</span>
                </span>
                <small>
                  {pc.online
                    ? "online"
                    : pc.last_seen
                      ? `offline, last seen ${duration(Date.now() - pc.last_seen)} ago`
                      : "offline"}
                </small>
                {moved && (
                  <small className="c-amber">
                    Taken over by {moved.new_address} (was {moved.old_address}) {duration(Date.now() - moved.at)} ago.
                    If that was not you, remove this PC.
                  </small>
                )}
              </span>
              <button className="btn" onClick={() => setAsk({ kind: "rename", pc })}>
                Rename
              </button>
              <button className="btn dan" onClick={() => setAsk({ kind: "remove", pc })}>
                Remove
              </button>
            </div>
          );
        })}
      </div>
      <h3>Add a PC</h3>
      {pending.map((p) => (
        <p key={p.address + p.first_seen} className="note">
          <Icon name="pc" />
          <span>
            <b>{p.name}</b> ({p.os}, {p.address}) wants to join. Enter the code that PC shows, only if you started it.
          </span>
        </p>
      ))}
      <form className="row" onSubmit={(e) => void approve(e)}>
        <input className="inp mono" name="code" placeholder="Code shown on the new PC" aria-label="Code shown on the new PC" required autoComplete="off" />
        <button className="btn pri">Add</button>
      </form>
      {ask && <PcDialog {...ask} onClose={() => setAsk(null)} />}
    </section>
  );
}

function PcDialog({ kind, pc, onClose }: { kind: "rename" | "remove"; pc: PcInfo; onClose(): void }) {
  const [name, setName] = useState(pc.name);
  async function submit(e: SubmitEvent<HTMLFormElement>) {
    e.preventDefault();
    const r =
      kind === "rename"
        ? await api("/api/pcs/rename", { pc: pc.id, name })
        : await api("/api/pcs/revoke", { pc: pc.id });
    if (r.status >= 300) {
      toast(says(r, { name_taken: "Another PC has that name.", bad_name: "That name cannot be used." }), "err");
      return;
    }
    onClose();
  }
  const title = kind === "rename" ? `Rename ${pc.name}` : `Remove ${pc.name}?`;
  return (
    <Dialog label={title} onClose={onClose}>
      <form onSubmit={(e) => void submit(e)}>
        <DialogHead title={title} onClose={onClose} />
        <div className="db">
          {kind === "rename" ? (
            <input className="inp" value={name} maxLength={64} required ref={focusFirst} aria-label="Name" onChange={(e) => setName(e.target.value)} />
          ) : (
            <p>DeskRoost stops showing this PC at once. Nothing on the PC is stopped or deleted. To add it again you need a new code.</p>
          )}
        </div>
        <div className="df">
          <button type="button" className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className={`btn ${kind === "remove" ? "dan fill" : "pri"}`}>{kind === "remove" ? "Remove" : "Rename"}</button>
        </div>
      </form>
    </Dialog>
  );
}

function Appearance() {
  const look = useApp((s) => s.look);
  const pick = (key: "light" | "dark") => (
    <label className="li">
      <span className="grow">{key === "light" ? "When the device is light" : "When the device is dark"}</span>
      <select className="inp" value={look[key]} onChange={(e) => setLook({ [key]: e.target.value })}>
        {THEMES.filter((t) => t.kind === key).map((t) => (
          <option key={t.id} value={t.id}>
            {t.name}
          </option>
        ))}
      </select>
    </label>
  );
  return (
    <section className="sec">
      <h2>Appearance</h2>
      <div className="themes" role="group" aria-label="Theme">
        {THEMES.map((t) => (
          <button key={t.id} className="themetile" data-tt={t.id} aria-pressed={look.theme === t.id} onClick={() => setLook({ theme: t.id })}>
            <b>{t.name}</b>
            <span>
              <i className="c-blue">claude</i> <i className="c-green">ok</i> <i className="c-amber">waiting</i>
            </span>
          </button>
        ))}
        <button className="themetile" aria-pressed={look.theme === "system"} onClick={() => setLook({ theme: "system" })}>
          <b>Follow system</b>
          <span>Light or dark with the device</span>
        </button>
      </div>
      <div className="list rows">
        {look.theme === "system" && pick("light")}
        {look.theme === "system" && pick("dark")}
        <div className="li">
          <span className="grow">Density</span>
          <Segments<Look["density"]>
            label="Density"
            value={look.density}
            options={[
              ["comfortable", "Comfortable"],
              ["compact", "Compact"],
            ]}
            onChange={(density) => setLook({ density })}
          />
        </div>
        <div className="li">
          <span className="grow">Sidebar</span>
          <Segments<Look["rail"]>
            label="Sidebar"
            value={look.rail}
            options={[
              ["auto", "Auto"],
              ["labels", "Labels"],
              ["icons", "Icons"],
            ]}
            onChange={(rail) => setLook({ rail })}
          />
        </div>
        <div className="li">
          <span className="grow">Side bar of a chat</span>
          <Segments<Look["side"]>
            label="Side bar of a chat"
            value={look.side}
            options={[
              ["left", "Left"],
              ["right", "Right"],
            ]}
            onChange={(side) => setLook({ side })}
          />
        </div>
        <label className="li">
          <span className="two">
            <span>Interface text</span>
            <small>{look.ui} px</small>
          </span>
          <input type="range" min={13} max={19} value={look.ui} onChange={(e) => setLook({ ui: Number(e.target.value) })} />
        </label>
      </div>
      <TerminalText />
      <div className="list rows">
        <div className="li">
          <span className="two grow">
            <span>Fit terminals to this screen</span>
            <small>
              {look.fit
                ? "The tab in view is laid out for this screen. Typing in another terminal takes it back."
                : "Tabs keep the size of your other terminals, and the text shrinks until they fit."}
            </small>
          </span>
          <Switch on={look.fit} label="Fit terminals to this screen" onChange={(fit) => setLook({ fit })} />
        </div>
        <Keys of="labels" least={1} title="Prefix for all shortcuts" what="Puts a label on everything. Type it to press it. Space lists the keys that work without a label. Saved in this browser." />
        <Keys of="prefixes" least={0} title="tmux prefix in terminals" what="Then c new tab, z zoom, s or v split, x close. Twice cancels, a sends Ctrl+A. Saved in this browser." />
      </div>
    </section>
  );
}

const OTHER = "\n";
function TerminalText() {
  const pc = useCurrentPc();
  const several = useApp((s) => s.pcs.length > 1);
  const { term, font } = useApp((s) => currentText(s));
  const own = useApp((s) => !!s.look.own[s.pc ?? ""]);
  const [here] = useState(fontsHere);
  const [typing, setTyping] = useState(false);
  const other = typing || (font !== "" && !here.includes(font));
  const saved = "Saved in this browser only.";
  return (
    <>
      <h3>Terminal text</h3>
      <div className="list rows">
        {(several || own) && pc && (
          <div className="li">
            <span className="two grow">
              <span>Own text for {pc.name}</span>
              <small>
                {own ? `Size and font below are for ${pc.name} only.` : "Size and font below are for all PCs without their own."} {saved}
              </small>
            </span>
            <Switch on={own} label={`Own terminal text for ${pc.name}`} onChange={setOwnText} />
          </div>
        )}
        <label className="li">
          <span className="two">
            <span>Size</span>
            <small>{term} px · Ctrl+Shift+= and Ctrl+Shift+-</small>
          </span>
          <input type="range" min={TERM_MIN} max={TERM_MAX} step={0.5} value={term} onChange={(e) => setText({ term: Number(e.target.value) })} />
        </label>
        <label className="li">
          <span className="two grow">
            <span>Font</span>
            <small>Fonts installed on the device you look at.</small>
          </span>
          <select
            className="inp"
            value={other ? OTHER : font}
            onChange={(e) => {
              setTyping(e.target.value === OTHER);
              if (e.target.value !== OTHER) setText({ font: e.target.value });
            }}
          >
            <option value="">Standard</option>
            {here.map((f) => (
              <option key={f}>{f}</option>
            ))}
            <option value={OTHER}>Other…</option>
          </select>
        </label>
        {other && (
          <label className="li">
            <span className="two grow">
              <span>Name of the font</span>
              <small className={font && !hasFont(font) ? "c-amber" : ""}>
                {font && !hasFont(font) ? "Not installed on this device, so the standard font is shown." : "As the system lists it. Choose one with letters of equal width."}
              </small>
            </span>
            <input
              className="inp"
              defaultValue={here.includes(font) ? "" : font}
              maxLength={80}
              spellCheck={false}
              onBlur={(e) => setText({ font: e.target.value.trim() })}
              onKeyDown={(e) => e.key === "Enter" && setText({ font: e.currentTarget.value.trim() })}
            />
          </label>
        )}
      </div>
      <pre className="termtry" style={{ fontSize: term, fontFamily: fontStack(font, "var(--mono)") }}>
        {"$ claude  ~/WorkSpace\n0O 1lI {} [] => != │ ├── ✓"}
      </pre>
    </>
  );
}

function Account() {
  async function leave(path: string) {
    await api(path, {});
    await checkSession();
  }
  async function change(e: SubmitEvent<HTMLFormElement>) {
    e.preventDefault();
    const form = e.currentTarget;
    const data = new FormData(form);
    const r = await api("/api/password", { current: String(data.get("current")), new: String(data.get("new")) });
    if (r.status < 300) {
      form.reset();
      toast("Password changed. Other devices were logged out.", "ok");
    } else if (r.status === 429) toast(`Too many tries. Wait ${r.retryAfter ?? 30} seconds.`, "err");
    else toast(says(r, { wrong_password: "The current password is not right." }), "err");
  }
  return (
    <section className="sec">
      <h2>Login</h2>
      <form className="row wrap" onSubmit={(e) => void change(e)}>
        <input className="inp" type="password" name="current" placeholder="Current password" aria-label="Current password" required autoComplete="current-password" />
        <input className="inp" type="password" name="new" placeholder="New password" aria-label="New password" required minLength={12} autoComplete="new-password" />
        <button className="btn">Change password</button>
      </form>
      <div className="row wrap">
        <button className="btn" onClick={() => void leave("/api/logout")}>
          Log out
        </button>
        <button className="btn" onClick={() => void leave("/api/logout-all")}>
          Log out everywhere
        </button>
      </div>
    </section>
  );
}

/** Label keys: one stays, or nothing could be reached by keyboard from a terminal. */
function Keys({ of, title, what, least }: { of: "labels" | "prefixes"; title: string; what: string; least: number }) {
  const keys = useApp((s) => s.look[of]);
  const [waits, setWaits] = useState(false);
  useEffect(() => {
    if (!waits) return;
    return recordKey((chord) => {
      setWaits(false);
      if (chord) setLook({ [of]: [...keys, chord] });
    });
  }, [waits, keys, of]);
  return (
    <div className="li wrap">
      <span className="two grow">
        <span>{title}</span>
        <small>{waits ? "Press the key you want, as you will press it later. Esc stops." : what}</small>
      </span>
      <span className="chords">
        {keys.map((k) => (
          <span className="chord" key={k}>
            <kbd>{chordName(k)}</kbd>
            {keys.length > least && (
              <button className="btn ghost icon" aria-label={`Remove ${chordName(k)}`} title="Remove" onClick={() => setLook({ [of]: keys.filter((x) => x !== k) })}>
                <Icon name="x" />
              </button>
            )}
          </span>
        ))}
        <button className="btn" data-add-key={of} aria-pressed={waits} onClick={() => setWaits(!waits)} onBlur={() => setWaits(false)}>
          {waits ? "Press a key…" : "Add a key"}
        </button>
      </span>
    </div>
  );
}
