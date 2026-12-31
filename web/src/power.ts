// Mirror of crates/proto/src/power.rs.

import type { Millis } from "./proto";

export type Keep = { mode: "minutes"; minutes: number } | { mode: "time"; time: string } | { mode: "chats" } | { mode: "forever" };
export type AwakeOption = "auto" | "screen" | "lid" | "low_battery";
export type Action = "power_off" | "restart" | "suspend" | "lock";
export type Rule = "wait" | "skip" | "ignore";
/** Dates are `YYYY-MM-DD`, times `HH:MM`, both on the clock of the PC. Day 0 is Monday. */
export type When =
  | { at: "once"; date: string; time: string }
  | { at: "daily"; time: string }
  | { at: "days"; days: number[]; time: string }
  | { at: "after"; minutes: number }
  | { at: "chats" };
export interface Schedule {
  id: number;
  on: boolean;
  action: Action;
  when: When;
  chat: Rule;
  user: Rule;
  cpu: Rule;
  wait_minutes: number;
  warn_minutes: number;
}
export interface Awake {
  keep: Keep | null;
  until: Millis | null;
  auto: boolean;
  screen: boolean;
  lid: boolean;
  low_battery: boolean;
  /** The PC is really kept from sleeping now. */
  held: boolean;
  problem: string | null;
  stopped: { at: Millis; why: string } | null;
  battery: { percent: number; in_use: boolean } | null;
  screen_unsupported: boolean;
}
export type Permission = "yes" | "password" | "no" | "missing" | "unknown";
export interface Pending {
  id: number;
  schedule: number;
  action: Action;
  by: string;
  /** `null` while it waits. */
  at: Millis | null;
  gives_up: Millis | null;
  waits_for: string[];
}
export interface Entry {
  at: Millis;
  action: Action;
  by: string;
  outcome: "done" | "skipped" | "cancelled" | "failed";
  detail: string;
}
export interface State {
  zone: string | null;
  runs_hub: boolean;
  awake: Awake;
  others: { name: string; why: string }[];
  can: { power_off: Permission; restart: Permission; suspend: Permission; fix: string | null };
  schedules: { schedule: Schedule; next: Millis | null }[];
  pending: Pending[];
  history: Entry[];
  /** Missing on an older PC, `null` when it cannot be turned on and off from here. */
  display?: Display | null;
}
export interface Display {
  off: boolean;
  locked: boolean;
  /** Turning it off also locks it. */
  locks: boolean;
  /** Seconds without use. 0: never. */
  blank_after: number;
}
export type Req =
  | { do: "state" }
  | { do: "refresh" }
  | { do: "awake"; keep: Keep | null }
  | { do: "set"; option: AwakeOption; on: boolean }
  | { do: "now"; action: Action; phone: boolean }
  | { do: "screen"; on: boolean }
  | { do: "blank_after"; seconds: number }
  | { do: "save"; schedule: Schedule }
  | { do: "delete"; id: number }
  | { do: "turn"; id: number; on: boolean }
  | { do: "run"; id: number; phone: boolean }
  | { do: "postpone"; pending: number }
  | { do: "cancel"; pending: number };
export type Reply = { is: "state"; data: State } | { is: "done" };
