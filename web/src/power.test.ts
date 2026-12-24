import { describe, expect, it } from "vitest";
import type { Awake } from "./power";
import { awakeShort, awakeText, clock, moment, wall } from "./powerText";

const at = (text: string) => Date.parse(text);
const off: Awake = {
  keep: null,
  until: null,
  auto: false,
  screen: false,
  lid: false,
  low_battery: true,
  held: false,
  problem: null,
  stopped: null,
  battery: null,
  screen_unsupported: false,
};

describe("times are those of the PC", () => {
  it("whatever the zone of the browser is", () => {
    expect(wall(at("2026-12-23T18:45:00Z"), "Asia/Kolkata")).toEqual({ date: "2026-12-24", time: "00:15" });
    expect(wall(at("2026-10-25T01:30:00Z"), "Europe/Berlin")).toEqual({ date: "2026-10-25", time: "02:30" });
    expect(wall(at("2026-12-23T12:00:00Z"), "Not/AZone").date).toMatch(/^2026-12-2/);
  });
  it("and the day is counted there", () => {
    const now = at("2026-12-23T17:00:00Z"); // 22:30 in Kolkata
    expect(moment(at("2026-12-23T18:00:00Z"), "Asia/Kolkata", now)).toBe("today 23:30");
    expect(moment(at("2026-12-23T18:45:00Z"), "Asia/Kolkata", now)).toBe("tomorrow 00:15");
    expect(moment(at("2026-12-22T18:00:00Z"), "Asia/Kolkata", now)).toBe("yesterday 23:30");
    expect(moment(at("2026-12-26T22:30:00Z"), "Asia/Kolkata", now)).toBe("Sun 27 Dec 04:00");
  });
});

it("a countdown never goes below zero", () => {
  expect([598_100, 61_000, 5_000, -5_000, 4_800_000].map(clock)).toEqual(["9:59", "1:01", "0:05", "0:00", "1:20:00"]);
});

describe("keep awake", () => {
  const now = at("2026-12-23T12:00:00Z");
  const text = (a: Partial<Awake>, running: string[] = [], silent: string[] = []) =>
    awakeText({ ...off, ...a }, { running, silent, hooks: true }, "lark", "UTC", now);
  it("says what it is doing", () => {
    expect(text({})).toBe("Off. lark sleeps by its own settings.");
    expect(text({ auto: true }, ["kiln"])).toBe("On while a Claude chat is running (1 running)");
    expect(text({ keep: { mode: "minutes", minutes: 60 }, until: now + 3_000_000 })).toBe("On for 50 min more, until today 12:50");
    expect(text({ stopped: { at: now, why: "the time is over" } })).toBe("Off since today 12:00: the time is over.");
  });
  it("does not promise an end it cannot see", () => {
    expect(text({ keep: { mode: "chats" } }, [], ["kiln"])).toContain("may not end by itself");
  });
  it("is short in the top bar", () => {
    expect(awakeShort({ ...off, keep: { mode: "time", time: "18:00" }, until: now + 3_900_000 }, now)).toBe("1h 05m");
    expect(awakeShort({ ...off, keep: { mode: "forever" } }, now)).toBe("on");
    expect(awakeShort({ ...off, auto: true }, now)).toBe("chats");
  });
});
