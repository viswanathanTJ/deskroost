import { expect, test } from "vitest";
import { BAR, changeItem, isProblem, levelOf, moveItem, readBar } from "./bar";

const of = (id: string) => BAR.items.find((i) => i.id === id)!;
test("a saved bar keeps its order and gets new items at the end", () => {
  const bar = readBar({ items: [{ ...of("week"), show: false }, of("cpu"), { ...of("cpu") }, { ...of("cpu"), id: "gone" as never }] });
  expect(bar.items.map((i) => i.id).slice(0, 3)).toEqual(["week", "cpu", "ram"]);
  expect(bar.items).toHaveLength(BAR.items.length);
  expect(bar.items[0]?.show).toBe(false);
  expect(bar.zone).toEqual(BAR.zone);
  expect(readBar(undefined)).toEqual(BAR);
  expect(readBar({ items: [{ ...of("temp"), at: 0 }] }).items[0]?.at).toBe(80);
});
test("moving stays inside the list", () => {
  const ids = (b: typeof BAR) => b.items.map((i) => i.id);
  expect(ids(moveItem(BAR, "swap", 0)).slice(0, 3)).toEqual(["swap", "cpu", "ram"]);
  expect(ids(moveItem(BAR, "cpu", 1)).slice(0, 2)).toEqual(["ram", "cpu"]);
  expect(moveItem(BAR, "cpu", -1)).toBe(BAR);
  expect(moveItem(BAR, "battery", 9)).toBe(BAR);
});
test("a problem lasts until it is clearly better", () => {
  expect(isProblem(of("disk"), 89, false)).toBe(false);
  expect(isProblem(of("disk"), 90, false)).toBe(true);
  expect(isProblem(of("disk"), 86, true)).toBe(true);
  expect(isProblem(of("disk"), 84, true)).toBe(false);
  expect(isProblem(of("ram"), null, true)).toBe(false);
});
test("a battery is a problem only when low and in use", () => {
  expect(isProblem(of("battery"), 10, false, true)).toBe(true);
  expect(isProblem(of("battery"), 10, false, false)).toBe(false);
  expect(isProblem(of("battery"), 80, false, true)).toBe(false);
  expect(levelOf(of("battery"), 80, true)).toBe("");
});
test("colours follow the chosen limit", () => {
  expect(levelOf(of("swap"), 55)).toBe("warn");
  expect(levelOf(of("swap"), 80)).toBe("crit");
  const low = changeItem(BAR, "cpu", { at: 60 }).items[0]!;
  expect(levelOf(low, 61)).toBe("crit");
});
