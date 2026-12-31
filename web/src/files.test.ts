import { expect, it, test } from "vitest";
import { crumbs, type Entry, isIn, join, nameOf, parentOf, shown, sorted, stemLength, picturesIn, typedPath, pathIn } from "./files";

const entry = (name: string, kind: Entry["kind"], size = 0, modified = 0): Entry => ({ name, kind, size, modified, writable: true });

it("shows names that are not text, or that try to look like another", () => {
  expect(shown("caf\0e9.txt")).toBe("caf\ufffd.txt");
  expect(shown("a\nb\u202egpj.exe")).toBe("a\ufffdb\ufffdgpj.exe");
  expect(shown("café 日本 🦀")).toBe("café 日本 🦀");
});
it("walks paths", () => {
  expect([join("/", "a"), join("/a", "b"), parentOf("/a/b"), parentOf("/a"), nameOf("/a/b")]).toEqual(["/a", "/a/b", "/a", "/", "b"]);
  expect([isIn("/home/ab", "/home/a"), isIn("/home/a", "/home/a"), isIn("/x", "/")]).toEqual([false, true, true]);
});
it("starts the breadcrumb at home when it can", () => {
  expect(crumbs("/home/me/src/app", "/home/me").map((c) => c.name)).toEqual(["Home", "src", "app"]);
  expect(crumbs("/etc/x\0ff", "/home/me")).toEqual([
    { name: "/", path: "/" },
    { name: "etc", path: "/etc" },
    { name: "x\ufffd", path: "/etc/x\0ff" },
  ]);
  expect(crumbs("/", null)).toEqual([{ name: "/", path: "/" }]);
});
it("sorts by name, size and time", () => {
  const all = [entry("b10", "file", 5, 1), entry("b9", "file", 9, 3), entry("Z", "folder", 0, 2), entry("a", "folder", 0, 4)];
  const order = (key: "name" | "size" | "modified", down: boolean) => sorted(all, { key, down }).map((e) => e.name);
  expect(order("name", false)).toEqual(["a", "Z", "b9", "b10"]);
  expect(order("name", true)).toEqual(["Z", "a", "b10", "b9"]);
  expect(order("size", true)).toEqual(["a", "Z", "b9", "b10"]);
  expect(order("modified", true)).toEqual(["a", "b9", "Z", "b10"]);
});
it("keeps the ending when renaming", () => {
  expect([stemLength("a.txt", false), stemLength(".bashrc", false), stemLength("v1.2", true)]).toEqual([1, 7, 4]);
});

it("splits a typed path", () => {
  const at = (t: string) => typedPath(t, "/home/sam");
  expect(at("shop")).toBe(null);
  expect(at("~x")).toBe(null);
  expect(at("~")).toEqual({ folder: "/home/sam", start: "" });
  expect(at("~/co")).toEqual({ folder: "/home/sam", start: "co" });
  expect(at("~/code/")).toEqual({ folder: "/home/sam/code", start: "" });
  expect(at("/")).toEqual({ folder: "/", start: "" });
  expect(at("/et")).toEqual({ folder: "/", start: "et" });
  expect(at("//a//b")).toEqual({ folder: "/a", start: "b" });
});

test("a path in a typed text", () => {
  const at = (text: string) => pathIn(text, "/home/me/code", "/home/me");
  expect(["notes", "a.b", ""].map(at)).toEqual([null, null, null]);
  expect([" /etc/hosts\n", "/etc//x/", "'/a b/c'", "~/x", "~", "src/a.rs", "../b/c", "file:///a%20b"].map(at)).toEqual(["/etc/hosts", "/etc/x", "/a b/c", "/home/me/x", "/home/me", "/home/me/code/src/a.rs", "/home/me/b/c", "/a b"]);
});

it("finds pictures in what is pasted, unless text comes along", () => {
  const png = { type: "image/png" };
  const data = (types: string[], files: object[]) => ({ types, files }) as unknown as DataTransfer;
  expect(picturesIn(data(["Files"], [png, { type: "application/pdf" }]))).toEqual([png]);
  expect(picturesIn(data(["text/plain", "Files"], [png]))).toEqual([]);
  expect(picturesIn(null)).toEqual([]);
});
