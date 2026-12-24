// Power in words and numbers. Times are shown on the clock of the PC, not of the browser.

import type { Action, Awake, Entry, Pending, Permission, Schedule, When } from "./power";
import type { Millis } from "./proto";

export const ACTIONS: Record<Action, { name: string; icon: string }> = {
  power_off: { name: "Power off", icon: "power" },
  restart: { name: "Restart", icon: "refresh" },
  suspend: { name: "Suspend", icon: "moon" },
  lock: { name: "Lock", icon: "lock" },
};
export const DAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/** `2026-12-23` and `23:30` in a time zone. */
export function wall(at: Millis, zone: string | null): { date: string; time: string } {
  const parts = (timeZone: string | undefined) =>
    new Intl.DateTimeFormat("en-CA", {
      timeZone,
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
      hourCycle: "h23",
    }).formatToParts(at);
  let all: Intl.DateTimeFormatPart[];
  try {
    all = parts(zone ?? undefined);
  } catch {
    // A zone this browser does not know.
    all = parts(undefined);
  }
  const get = (type: string) => all.find((p) => p.type === type)?.value ?? "";
  return { date: `${get("year")}-${get("month")}-${get("day")}`, time: `${get("hour")}:${get("minute")}` };
}

const utcDay = (date: string) => Date.parse(`${date}T00:00:00Z`) / 86_400_000;
/** `today 23:30`, `tomorrow 07:00`, `Sun 27 Dec 04:00`. */
export function moment(at: Millis, zone: string | null, now = Date.now()): string {
  const { date, time } = wall(at, zone);
  const days = utcDay(date) - utcDay(wall(now, zone).date);
  const near = { "-1": "yesterday", "0": "today", "1": "tomorrow" }[String(days)];
  if (near) return `${near} ${time}`;
  const day = new Date(`${date}T00:00:00Z`);
  const text = day.toLocaleDateString("en-GB", { weekday: "short", day: "numeric", month: "short", timeZone: "UTC" });
  return `${text.replace(",", "")} ${time}`;
}

/** `9:58`, `1:20:00`. */
export function clock(ms: number): string {
  const s = Math.max(0, Math.ceil(ms / 1000));
  const two = (n: number) => String(n).padStart(2, "0");
  const h = Math.floor(s / 3600);
  return h ? `${h}:${two(Math.floor(s / 60) % 60)}:${two(s % 60)}` : `${Math.floor(s / 60)}:${two(s % 60)}`;
}

export function whenText(w: When): string {
  switch (w.at) {
    case "once":
      return `once on ${w.date} at ${w.time}`;
    case "daily":
      return `every day at ${w.time}`;
    case "days":
      return `${w.days.map((d) => DAYS[d]).join(", ")} at ${w.time}`;
    case "after":
      return `${w.minutes} min after it is switched on`;
    case "chats":
      return "when all Claude chats have finished";
  }
}
export const scheduleName = (s: Schedule) => `${ACTIONS[s.action].name} ${whenText(s.when)}`;

export function tags(s: Schedule): string[] {
  const rule = (r: Schedule["chat"], wait: string, skip: string) => (r === "wait" ? [wait] : r === "skip" ? [skip] : []);
  return [
    ...rule(s.when.at === "chats" ? "ignore" : s.chat, "waits for chats", "skips if chats run"),
    ...rule(s.user, "waits while in use", "skips while in use"),
    ...rule(s.cpu, "waits if busy", "skips if busy"),
    s.warn_minutes ? `warns ${s.warn_minutes} min before` : "no warning",
  ];
}

export interface ChatsNow {
  /** Working or waiting for an answer. */
  running: string[];
  /** Report no state, so nobody can tell. */
  silent: string[];
  /** At least one chat reports its state, so it is known when they run. */
  hooks: boolean;
}
/** Why DeskRoost cannot tell when chats run, or `null` when it can. */
export const blind = (c: ChatsNow): string | null =>
  !c.silent.length
    ? null
    : c.hooks
      ? `${c.silent.join(", ")} reports no state, so DeskRoost cannot tell whether it is running.`
      : "Claude Code does not tell here when a chat is running.";

/** `50 min`, `1 h 5 min`. */
function left(ms: number): string {
  const minutes = Math.max(1, Math.round(ms / 60_000));
  const h = Math.floor(minutes / 60);
  return h ? `${h} h${minutes % 60 ? ` ${minutes % 60} min` : ""}` : `${minutes} min`;
}

/** One line about keep awake, for the Power screen and menus. */
export function awakeText(a: Awake, chats: ChatsNow, pc: string, zone: string | null, now = Date.now()): string {
  const n = `${chats.running.length} running`;
  if (!a.keep) {
    if (a.auto && chats.running.length && !(a.low_battery && a.battery?.in_use && a.battery.percent < 20))
      return `On while a Claude chat is running (${n})`;
    if (a.stopped) return `Off since ${moment(a.stopped.at, zone, now)}: ${a.stopped.why}.`;
    return `Off. ${pc} sleeps by its own settings.`;
  }
  switch (a.keep.mode) {
    case "forever":
      return "On until you turn it off";
    case "chats":
      return chats.silent.length
        ? `On until all Claude chats finish. ${chats.silent.join(", ")} reports no state, so this may not end by itself.`
        : `On until all Claude chats finish (${n})`;
    default:
      return `On for ${left((a.until ?? now) - now)} more, until ${moment(a.until ?? now, zone, now)}`;
  }
}
/** The same for the top bar: `1h 05m`, `12 min`, `chats`, `on`. */
export function awakeShort(a: Awake, now = Date.now()): string {
  if (a.until) {
    const minutes = Math.max(1, Math.round((a.until - now) / 60_000));
    return minutes >= 60 ? `${Math.floor(minutes / 60)}h ${String(minutes % 60).padStart(2, "0")}m` : `${minutes} min`;
  }
  return a.keep?.mode === "forever" ? "on" : "chats";
}

export const refused = (p: Permission) => p === "password" || p === "no";

const OUTCOME: Record<Entry["outcome"], string> = { done: "Done", skipped: "Skipped", cancelled: "Cancelled", failed: "Failed" };
export const outcomeText = (e: Entry) => (e.detail ? `${OUTCOME[e.outcome]}: ${e.detail}` : OUTCOME[e.outcome]);

export const waitText = (p: Pending) => p.waits_for.join(", ") || "checking the conditions";
