import { expect, test } from "vitest";
import { changeText, fontStack, ownText, termText } from "./fonts";

test("a PC can have its own terminal text", () => {
  let look = { term: 16, font: "", own: {} };
  look = { ...look, ...changeText(look, "a", { term: 14 }) };
  expect(termText(look, "a")).toBe(look);
  look = { ...look, ...ownText(look, "a", true) };
  look = { ...look, ...changeText(look, "a", { font: "Hack" }) };
  look = { ...look, ...changeText(look, "b", { term: 20 }) };
  expect(termText(look, "a")).toEqual({ term: 14, font: "Hack" });
  expect(termText(look, "b")).toMatchObject({ term: 20, font: "" });
  look = { ...look, ...ownText(look, "a", false) };
  expect(termText(look, "a").term).toBe(20);
});

test("a font name cannot break the style", () => {
  expect(fontStack("", "monospace")).toBe("monospace");
  expect(fontStack('My "Font"; x', "monospace")).toBe('"My Font x", monospace');
});
