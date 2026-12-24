import { expect, test } from "vitest";
import { clock, deviceName, randomTopic, readClock, type Rule, ruleText } from "./alertsText";

const rule: Rule = { on: true, above: 90, lasts: 5, repeat: 30, back: true, channels: [] };

test("rules in words", () => {
  expect(ruleText("ram", rule)).toBe("above 90% for 5 min · repeat after 30 min");
  expect(ruleText("drive", { ...rule, lasts: 0, repeat: 360 })).toBe("above 90% · repeat after 6 h");
  expect(ruleText("process", { ...rule, above: 8, lasts: 10, repeat: 0 })).toBe("above 8 GB for 10 min");
  expect(ruleText("weekly", { ...rule, above: 80, repeat: 0 })).toBe("at 80%, again at 95%");
  expect(ruleText("ram", { ...rule, on: false })).toBe("off");
});

test("chats in words", () => {
  expect(ruleText("waiting", { ...rule, lasts: 1, repeat: 15 })).toBe("waiting longer than 1 min · repeat after 15 min");
  expect(ruleText("waiting", { ...rule, lasts: 0, repeat: 0 })).toBe("at once");
  expect(ruleText("done", { ...rule, lasts: 2 })).toBe("after 2 min of work or more");
});

test("names of browsers", () => {
  const phone = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Mobile Safari/537.36";
  expect(deviceName(phone, false)).toBe("Chrome on Android");
  expect(deviceName(phone, true)).toBe("Brave on Android");
});

test("times of day", () => {
  expect(clock(7 * 60 + 5)).toBe("07:05");
  expect(readClock("23:30")).toBe(1410);
  expect(readClock("")).toBeNull();
});

test("a random topic fits the rules of the hub", () => {
  expect(randomTopic()).toMatch(/^[-_A-Za-z0-9]{12,64}$/);
  expect(randomTopic()).not.toBe(randomTopic());
});
