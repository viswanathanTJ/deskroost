import { expect, test } from "vitest";
import { languageOf, painter, type Piece } from "./code";

const paint = (name: string, text: string) => {
  const l = languageOf(name);
  if (!l) throw new Error("plain");
  const p = painter(l);
  return text.split("\n").map(p);
};
const only = (kind: Piece[0], lines: Piece[][]) => lines.flat().filter((p) => p[0] === kind).map((p) => p[1]);

test("no letter is lost or added", () => {
  const text = "fn a<'a>(x: &'a str) -> char { 'x' } // it's \"so\"\n/* one\ntwo */ let s = \"a \\\" b\nc\"; \\ 'பணி 0x1f 1.5e3 🙂\n\\";
  for (const name of ["a.rs", "a.ts", "a.py", "a.sql", "a.html", "Makefile", "a.lua", "a.yml"])
    expect(paint(name, text).map((l) => l.map((p) => p[1]).join("")).join("\n")).toBe(text);
});

test("what goes on in the next line", () => {
  expect(only("com", paint("a.rs", "a /* b\nc */ d // e"))).toEqual(["/* b", "c */", "// e"]);
  expect(only("str", paint("a.ts", "`a\nb` + 'c\nd'"))).toEqual(["`a", "b`", "'c", "'"]);
  expect(only("str", paint("a.py", '"""a\n"b"\n"""'))).toEqual(['"""a', '"b"', '"""']);
});

test("words, names and numbers", () => {
  const rust = paint("a.rs", "pub fn go<'a>(n: Vec<u8>) { println!(\"{}\", 0xff_u8); let c = '\\''; }");
  expect(only("key", rust)).toEqual(["pub", "fn", "u8", "let"]);
  expect(only("fun", rust)).toEqual(["println"]);
  expect(only("type", rust)).toEqual(["Vec"]);
  expect(only("num", rust)).toEqual(["0xff_u8"]);
  expect(only("str", rust)).toEqual(['"{}"', "'\\''"]);
  expect(only("com", paint("a.sh", "echo $# a#b # c"))).toEqual(["# c"]);
  expect(only("key", paint("a.sql", "SELECT a from b"))).toEqual(["SELECT", "from"]);
});

test("by the name of the file", () => {
  expect(languageOf("/x/Dockerfile")).not.toBeNull();
  expect(languageOf("/x.rs/.bashrc")).not.toBeNull();
  for (const name of ["/a/notes.md", "/a/LICENSE", "/a.rs/plain.txt"]) expect(languageOf(name)).toBeNull();
});
