import { expect, test } from "vitest";
import type { DriveSample } from "./proto";
import { tooFull, tooHot } from "./warnings";

const none = new Set<string>();
const at = (name: string, value: number) => ({ name, value });

test("every part has its own limit", () => {
  expect(tooHot([at("Processor", 84), at("Battery", 36), at("Wi-Fi", 65), at("Drive (NVMe)", 49), at("Graphics memory", 90)], none)).toEqual([]);
  expect(tooHot([at("Processor", 86), at("Battery 2", 62)], none)).toEqual([
    { name: "Battery 2", value: 62, crit: true },
    { name: "Processor", value: 86, crit: false },
  ]);
});
test("the sign stays until it is clearly cooler", () => {
  const hot = new Set(["Processor"]);
  expect(tooHot([at("Processor", 81)], hot)).toHaveLength(1);
  expect(tooHot([at("Processor", 81)], none)).toHaveLength(0);
  expect(tooHot([at("Processor", 79)], hot)).toHaveLength(0);
});
test("only drives above 90 %, and not the small ones", () => {
  const drive = (mount: string, gb: number, used: number) => ({ mount, total: gb * 1e9, available: gb * 1e9 * (1 - used / 100) }) as DriveSample;
  expect(tooFull([drive("/", 500, 89.9), drive("/home", 500, 91), drive("/data", 900, 97), drive("/boot", 1, 99)]).map((d) => d.mount)).toEqual(["/data", "/home"]);
});
