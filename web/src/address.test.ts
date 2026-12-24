import { expect, test } from "vitest";
import { address, chatAddress, fileAddress, folderAddress, readAddress } from "./address";

test("an address names the PC and the screen", () => {
  for (const pc of ["fedora", "my pc/2 #1", "பணி"]) expect(readAddress(address(pc, "chats"))).toEqual({ pc, screen: "chats", file: null, folder: null, chat: null });
  expect(readAddress("#/chats")).toEqual({ pc: null, screen: "chats", file: null, folder: null, chat: null });
  expect(readAddress("")).toEqual({ pc: null, screen: null, file: null, folder: null, chat: null });
  expect(readAddress("#/%E0%A4%A/chats")).toEqual({ pc: null, screen: "chats", file: null, folder: null, chat: null });
});

test("the address of a file", () => {
  for (const file of ["/home/me/notes.md", "/a b/50% #1?.html", "/பகுதி 2.png", "/file/disk", "/bad\0ff"])
    expect(readAddress(fileAddress("my pc/2", file))).toEqual({ pc: "my pc/2", screen: "disk", file, folder: null, chat: null });
  expect(readAddress("#/lark/file/%E0%A4%A").file).toBe(null);
});

test("the address of a chat", () => {
  expect(readAddress(chatAddress("my pc/2", "ab-1"))).toEqual({ pc: "my pc/2", screen: "chats", file: null, folder: null, chat: "ab-1" });
});

test("the address of a folder", () => {
  for (const folder of ["/", "/home/me", "/a b/50% #1?", "/பகுதி 2", "/disk/file", "/bad\0ff"])
    expect(readAddress(folderAddress("my pc/2", folder))).toEqual({ pc: "my pc/2", screen: "disk", file: null, folder, chat: null });
  expect(readAddress("#/lark/disk").folder).toBe(null);
});

test("a path pasted behind an address", () => {
  expect(readAddress("#/lark/disk/home/me/a b.txt")).toMatchObject({ pc: "lark", folder: "/home/me/a b.txt" });
  // The browser changes the space but not the percent sign.
  expect(readAddress("#/lark/disk//home/me/50%%20off/")).toMatchObject({ pc: "lark", folder: "/home/me/50% off" });
  expect(readAddress("#//home/me/x.md")).toMatchObject({ pc: null, screen: "disk", folder: "/home/me/x.md" });
});
