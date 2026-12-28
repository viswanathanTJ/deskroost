// The Alerts API, and notifications in this browser while DeskRoost is open.

import { useSyncExternalStore } from "react";
import { api } from "./hub";
import { canPush, open as openAbout, pushId, pushOn, type Target, turnPushOff, turnPushOn } from "./push";
import { getState, go, onChange } from "./state";
import type { AlertsView } from "./alertsText";
import { toast } from "./ui";

export * from "./alertsText";

// ------------------------------------------------------------ state

interface Known {
  view: AlertsView | null;
  /** Why the last question failed. */
  failed: string | null;
}
let known: Known = { view: null, failed: null };
const listeners = new Set<() => void>();
function learn(next: Partial<Known>) {
  known = { ...known, ...next };
  for (const l of listeners) l();
}
export const useAlerts = (): Known =>
  useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => known,
  );

const NO_HUB = "The hub cannot be reached.";
export type Result<T> = { ok: true; value: T } | { ok: false; why: string };

export async function call<T>(path: string, body?: unknown): Promise<Result<T>> {
  try {
    const r = await api<T & { message?: string }>(`/api/alerts${path}`, body);
    if (r.status === 200 && r.body) return { ok: true, value: r.body };
    return { ok: false, why: r.body?.message ?? `The hub refused (error ${r.status}).` };
  } catch {
    return { ok: false, why: NO_HUB };
  }
}
export async function load() {
  const r = await call<AlertsView>("");
  learn(r.ok ? { view: r.value, failed: null } : { failed: r.why });
}
/** For calls that answer with the whole view. Returns what went wrong. */
export async function change(path: string, body: unknown): Promise<string | null> {
  const r = await call<AlertsView>(path, body);
  if (r.ok) {
    learn({ view: r.value, failed: null });
    return null;
  }
  // A failed test, for example, changes the state of its channel.
  void load();
  return r.why;
}
/** The same, and tells the user. */
export async function act(path: string, body: unknown, done?: string): Promise<boolean> {
  const why = await change(path, body);
  if (why) toast(why, "err");
  else if (done) toast(done, "ok");
  return !why;
}

// ------------------------------------------------------------ this browser

/** Number of the last message shown here. Missing: notifications are off in this browser. */
const LAST = "deskroost-alerts-last";
const EVERY = 15_000;

function kept(): number | null {
  try {
    const last = localStorage.getItem(LAST);
    return last === null ? null : Number(last) || 0;
  } catch {
    return null;
  }
}
/** Why this browser cannot show notifications, or `null`. */
export function browserProblem(): string | null {
  if (!("Notification" in window)) {
    return isSecureContext
      ? "This browser has no notifications for open pages."
      : "Browsers show notifications only when DeskRoost is opened with https.";
  }
  return Notification.permission === "denied"
    ? "This browser blocks notifications from DeskRoost. Allow them in the site settings of the browser."
    : null;
}
/** Shown only while DeskRoost is open, because this browser has no push. */
export const pageOnly = () => !pushOn() && browserOn();
export const browserOn = () => pushOn() || (kept() !== null && "Notification" in window && Notification.permission === "granted");

/** Must be called from a click: the browser asks the user. */
export async function allowBrowser(): Promise<string | null> {
  if (!browserProblem()) await Notification.requestPermission();
  const problem = browserProblem();
  if (problem) return problem;
  if (Notification.permission !== "granted") return "The browser was not allowed to show notifications.";
  return null;
}
/** Sends a notification the same way as an alert. */
export async function testBrowser(): Promise<string | null> {
  if (!pushOn()) return notify("deskroost-test", "DeskRoost · test", "This browser shows alerts while DeskRoost is open.");
  const r = await call("/push/test", { id: pushId() });
  return r.ok ? null : r.why;
}
export async function turnBrowserOn(): Promise<string | null> {
  let missing: string | null = null;
  if (canPush()) {
    const view = await call<AlertsView>("");
    if (!view.ok) return view.why;
    missing = await turnPushOn(view.value.push_key);
    if (!missing) {
      // One notification each, not one from the page too.
      localStorage.removeItem(LAST);
      await load();
      return testBrowser();
    }
  }
  const shown = notify("deskroost-allowed", "Notifications are on", "They are shown while DeskRoost is open in this browser.");
  if (shown) return missing ?? shown;
  const r = await call<{ last: number }>("/inbox");
  if (!r.ok) return r.why;
  try {
    localStorage.setItem(LAST, String(r.value.last));
  } catch {
    return "This browser does not keep settings for DeskRoost, so notifications cannot stay on.";
  }
  learn({});
  return null;
}
export async function turnBrowserOff() {
  localStorage.removeItem(LAST);
  await turnPushOff();
  await load();
}

/** A click goes to what it is `about`, as one on a push notification does, and otherwise to Alerts. */
export function notify(tag: string, title: string, body: string, about?: Target): string | null {
  try {
    const n = new Notification(title, { body, tag, icon: "/icon-192.png" });
    n.onclick = () => {
      focus();
      if (about) openAbout(about);
      else go("alerts");
      n.close();
    };
    return null;
  } catch {
    // Chrome on Android has the function, but refuses it to pages.
    return "This browser shows no notifications for open pages. On a phone use Telegram or ntfy.";
  }
}

async function look() {
  const after = kept();
  if (after === null || getState().auth !== "ready" || !pageOnly()) return;
  // An older hub does not say what a message is about.
  type Item = { id: number; title: string; lines: string[] } & Partial<Target>;
  const r = await call<{ last: number; items: Item[] }>(`/inbox?after=${after}`);
  // Another tab may have been faster, or notifications were turned off meanwhile.
  const now = kept();
  if (!r.ok || now === null) return;
  // One tag per message: two open tabs show it once.
  for (const m of r.value.items) {
    const about = { rule: m.rule ?? null, pc: m.pc ?? null, pane: m.pane ?? null };
    if (m.id > now) notify(`deskroost-${m.id}`, `DeskRoost · ${m.title}`, m.lines.join("\n"), about);
  }
  if (r.value.last !== now) localStorage.setItem(LAST, String(r.value.last));
}
if (typeof window !== "undefined") setInterval(() => void look(), EVERY);

/** The address of a browser can change, and the hub may have forgotten it. */
let checked = false;
onChange(() => {
  if (checked || getState().auth !== "ready") return;
  checked = true;
  if (!pushOn()) return;
  void call<AlertsView>("").then((r) => {
    // Without the channel the user has turned notifications off for all browsers.
    if (r.ok && r.value.channels.some((c) => c.kind === "browser" && c.state !== "off")) void turnPushOn(r.value.push_key);
  });
});
