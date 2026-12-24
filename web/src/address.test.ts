import { expect, test } from "vitest";
import { address, chatAddress, fileAddress, readAddress } from "./address";

test("an address names the PC and the screen", () => {
  for (const pc of ["fedora", "my pc/2 #1", "பணி"]) expect(readAddress(address(pc, "chats"))).toEqual({ pc, screen: "chats", file: null, chat: null });
  expect(readAddress("#/chats")).toEqual({ pc: null, screen: "chats", file: null, chat: null });
  expect(readAddress("")).toEqual({ pc: null, screen: null, file: null, chat: null });
  expect(readAddress("#/%E0%A4%A/chats")).toEqual({ pc: null, screen: "chats", file: null, chat: null });
});

test("the address of a file", () => {
  for (const file of ["/home/me/notes.md", "/a b/50% #1?.html", "/பகுதி 2.png", "/file/disk", "/bad\0ff"])
    expect(readAddress(fileAddress("my pc/2", file))).toEqual({ pc: "my pc/2", screen: "disk", file, chat: null });
  expect(readAddress("#/lark/file/%E0%A4%A").file).toBe(null);
});

test("the address of a chat", () => {
  expect(readAddress(chatAddress("my pc/2", "ab-1"))).toEqual({ pc: "my pc/2", screen: "chats", file: null, chat: "ab-1" });
});
