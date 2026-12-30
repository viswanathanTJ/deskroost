// Notifications that arrive while DeskRoost is closed, and what a tap on one opens.

import { api } from "./hub";
import { getState, go, onChange, openChat, type Screen, selectPc, showPane, windowsOf } from "./state";
import { deviceName, screenFor } from "./alertsText";

/** Id of this browser at the hub. Missing: it gets no messages while DeskRoost is closed. */
const ID = "deskroost-push";

const SLOW = 30_000;

export const canPush = () => "serviceWorker" in navigator && "PushManager" in window && "Notification" in window;
export const pushId = (): string | null => {
  try {
    return localStorage.getItem(ID);
  } catch {
    return null;
  }
};
export const pushOn = () => pushId() !== null && canPush() && Notification.permission === "granted";

const bytes = (text: string) =>
  Uint8Array.from(atob(text.replaceAll("-", "+").replaceAll("_", "/")), (c) => c.charCodeAt(0));
const text = (data: ArrayBuffer | null) =>
  btoa(String.fromCharCode(...new Uint8Array(data ?? new ArrayBuffer(0))))
    .replaceAll("+", "-")
    .replaceAll("/", "_")
    .replace(/=+$/, "");

/** Asks the browser for an address and gives it to the hub. Returns what went wrong. */
export async function turnPushOn(hubKey: string): Promise<string | null> {
  try {
    await navigator.serviceWorker.register("/sw.js");
    const worker = await navigator.serviceWorker.ready;
    let sub = await worker.pushManager.getSubscription();
    // Made for another hub, or before its data was deleted.
    if (sub && text(sub.options.applicationServerKey) !== hubKey) {
      await sub.unsubscribe();
      sub = null;
    }
    sub ??= await Promise.race([
      worker.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: bytes(hubKey) }),
      // Without a way to the push service, Chrome waits forever.
      new Promise<never>((_, no) => setTimeout(() => no(new Error("no answer from the push service")), SLOW)),
    ]);
    const r = await api<{ id?: string; message?: string }>("/api/alerts/push", {
      old: pushId(),
      endpoint: sub.endpoint,
      key: text(sub.getKey("p256dh")),
      auth: text(sub.getKey("auth")),
      name: deviceName(navigator.userAgent, "brave" in navigator),
    });
    if (r.status !== 200 || !r.body?.id) return r.body?.message ?? `The hub refused (error ${r.status}).`;
    localStorage.setItem(ID, r.body.id);
    return null;
  } catch (e) {
    console.warn("push is not possible", e);
    return "brave" in navigator
      ? 'Brave needs "Use Google services for push messaging" switched on, under Settings, Privacy and security.'
      : "This browser could not reach its push service. Check the connection and try again.";
  }
}
export async function turnPushOff() {
  const id = pushId();
  localStorage.removeItem(ID);
  if (!canPush()) return;
  const worker = await navigator.serviceWorker.getRegistration();
  await (await worker?.pushManager.getSubscription())?.unsubscribe().catch(() => false);
  if (id) await api("/api/alerts/push/off", { id }).catch(() => null);
}

// ------------------------------------------------------------ a tap on a notification

export interface Target {
  rule: string | null;
  pc: string | null;
  pane: string | null;
}
let target: Target | null = null;

/** Goes there once the PC and its tabs are known. */
function follow() {
  if (!target) return;
  const s = getState();
  if (s.auth !== "ready" || !s.pcs.length) return;
  const { rule, pc: name, pane } = target;
  const pc = s.pcs.find((p) => p.name === name);
  if (pc && pc.id !== s.pc) {
    // Comes back here through the change.
    selectPc(pc.id);
    return;
  }
  const screen: Screen = screenFor(rule);
  if (!pane || !pc?.online) {
    target = null;
    go(screen);
    return;
  }
  const { tmux: tree, chats, old } = s.data[pc.id] ?? {};
  // A chat of the last minutes is not in the old list yet.
  if (!tree || old || (screen === "chats" && !chats)) return;
  target = null;
  if (screen === "chats") {
    const chat = chats?.find((c) => c.pane === pane)?.id;
    if (chat) openChat(chat);
    else go(screen);
    return;
  }
  if (windowsOf(tree).some((w) => w.panes.some((p) => p.id === pane))) showPane(pane);
  else go(screen);
}
export function open(t: Target) {
  target = t;
  follow();
}

if (typeof window !== "undefined") {
  onChange(follow);
  navigator.serviceWorker?.addEventListener("message", (e) => {
    if (e.data?.open) open(e.data.open);
  });
  const q = new URLSearchParams(location.search);
  if (q.has("rule") || q.has("pc")) {
    history.replaceState(null, "", `/${location.hash}`);
    open({ rule: q.get("rule"), pc: q.get("pc"), pane: q.get("pane") });
  }
}
