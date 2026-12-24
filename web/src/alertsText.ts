// What the hub sends about alerts, and rules in words.

import type { Millis, PcId } from "./proto";
import type { Screen } from "./state";

export type Kind = "telegram" | "discord" | "ntfy" | "email" | "webhook" | "browser";
export type RuleId =
  | "ram"
  | "process"
  | "cpu"
  | "drive"
  | "swap"
  | "heat"
  | "upload"
  | "offline"
  | "waiting"
  | "done"
  | "five_hour"
  | "weekly"
  | "forecast"
  | "reset";

export interface Rule {
  on: boolean;
  above: number;
  /** Minutes. */
  lasts: number;
  /** Minutes, 0 for never. */
  repeat: number;
  back: boolean;
  channels: Kind[];
}
export interface Channel {
  kind: Kind;
  state: "off" | "ok" | "failed";
  about: string | null;
  failed: string | null;
  last_sent: Millis | null;
  muted_until: Millis | null;
  follow_quiet: boolean;
  /** Without a value it is secret and cannot be shown. */
  fields: { name: string; value: string | null }[];
}
export interface Quiet {
  on: boolean;
  /** Minutes after midnight on the hub PC. */
  from: number;
  to: number;
}
export interface AlertsView {
  rules: Record<RuleId, Rule>;
  own: Record<PcId, Partial<Record<RuleId, Rule>>>;
  suggested: Record<RuleId, Rule & { range: [number, number] | null }>;
  channels: Channel[];
  hide_names: boolean;
  quiet: Quiet;
  /** Account rules are under "". */
  cannot: Record<PcId, Partial<Record<RuleId, string>>>;
  bot_problem: string | null;
  active: number;
  /** Browsers that get notifications while DeskRoost is closed. */
  devices: { id: string; name: string; failed: string | null }[];
  push_key: string;
  time: string;
  in_quiet_hours: boolean;
  /** Another hub that sends the alerts, and whether it does so now. */
  other: { address: string; sends: boolean } | null;
}
export interface AlertEvent {
  id: number;
  at: Millis;
  rule: RuleId | null;
  pc: string | null;
  title: string;
  text: string;
  state: "active" | "ended" | "info";
  ended_at: Millis | null;
  how: string | null;
  reminders: number;
  sent: { channel: Kind; state: "waiting" | "held" | "muted" | "other" | "sent" | "summary" | "dropped"; note: string | null }[];
}
export interface Previews {
  messages: { id: string; name: string; title: string; lines: string[]; good: boolean }[];
  commands: [string, string][];
  webhook: unknown;
  address: string | null;
}

export const ACCOUNT_RULES: RuleId[] = ["five_hour", "weekly", "forecast", "reset"];
/** Told once: they are news, not a state that lasts. */
export const NEWS: RuleId[] = ["done", "reset"];
export const ruleFor = (v: AlertsView, pc: PcId | null, id: RuleId): Rule => v.own[pc ?? ""]?.[id] ?? v.rules[id];

export const NAME: Record<Kind, string> = {
  telegram: "Telegram",
  discord: "Discord",
  ntfy: "ntfy",
  email: "Email",
  webhook: "Webhook",
  browser: "This browser",
};

const minutes = (m: number) => (m >= 60 && m % 60 === 0 ? `${m / 60} h` : `${m} min`);
export const UNIT: Partial<Record<RuleId, string>> = {
  ram: "%",
  process: "GB",
  cpu: "%",
  drive: "%",
  swap: "%",
  heat: "°C",
  upload: "Mbit/s",
  five_hour: "%",
  weekly: "%",
  forecast: "h early",
};
export function ruleText(id: RuleId, r: Rule): string {
  if (!r.on) return "off";
  const unit = UNIT[id] === "%" ? "%" : ` ${UNIT[id]}`;
  const what =
    id === "offline"
      ? `not reachable for ${minutes(r.lasts)}`
      : id === "waiting"
        ? r.lasts
          ? `waiting longer than ${minutes(r.lasts)}`
          : "at once"
        : id === "done"
          ? r.lasts
            ? `after ${minutes(r.lasts)} of work or more`
            : "every time"
        : id === "reset"
          ? "once, when a limit you used up is free again"
          : id === "forecast"
            ? `runs out ${r.above} h or more before the reset`
            : id === "five_hour"
              ? `at ${r.above}%`
              : id === "weekly"
                ? `at ${r.above}%${r.above < 95 ? ", again at 95%" : ""}`
                : `above ${r.above}${unit}${r.lasts ? ` for ${minutes(r.lasts)}` : ""}`;
  return r.repeat && !NEWS.includes(id) ? `${what} · repeat after ${minutes(r.repeat)}` : what;
}
export const clock = (m: number) => `${String(Math.floor(m / 60)).padStart(2, "0")}:${String(m % 60).padStart(2, "0")}`;
export function readClock(text: string): number | null {
  const m = /^(\d\d):(\d\d)/.exec(text);
  return m ? Number(m[1]) * 60 + Number(m[2]) : null;
}

/** The screen that shows what an alert is about. */
export const OPENS: Partial<Record<string, [Screen, string]>> = {
  ram: ["resources", "Open Resources"],
  process: ["resources", "Open Resources"],
  cpu: ["resources", "Open Resources"],
  swap: ["resources", "Open Resources"],
  heat: ["resources", "Open Resources"],
  upload: ["resources", "Open Resources"],
  drive: ["disk", "Open Disk"],
  waiting: ["chats", "Open Chats"],
  done: ["chats", "Open Chats"],
  five_hour: ["usage", "Open Claude usage"],
  weekly: ["usage", "Open Claude usage"],
  forecast: ["usage", "Open Claude usage"],
  reset: ["usage", "Open Claude usage"],
};
export const screenFor = (rule: string | null): Screen => OPENS[rule ?? ""]?.[0] ?? "alerts";

/** How this browser is listed next to the others, such as "Chrome on Android". */
export function deviceName(agent: string, brave: boolean): string {
  const pick = (list: [RegExp, string][], other: string) => list.find(([r]) => r.test(agent))?.[1] ?? other;
  const browser = brave
    ? "Brave"
    : pick([[/Edg/, "Edge"], [/OPR\//, "Opera"], [/SamsungBrowser/, "Samsung Internet"], [/Firefox/, "Firefox"], [/Chrome/, "Chrome"], [/Safari/, "Safari"]], "Browser");
  const system = pick([[/Android/, "Android"], [/iPhone|iPad/, "iOS"], [/Windows/, "Windows"], [/Mac OS/, "Mac"], [/Linux/, "Linux"]], "");
  return system ? `${browser} on ${system}` : browser;
}

/** Letters and digits that nobody can guess. */
export function randomTopic(): string {
  const abc = "abcdefghijkmnpqrstuvwxyz23456789";
  return `devsharp-${[...crypto.getRandomValues(new Uint8Array(20))].map((b) => abc[b % abc.length]).join("")}`;
}
