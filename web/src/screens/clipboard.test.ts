import { expect, test } from "vitest";
import { clipboardText } from "./term";

test("text a program puts into the clipboard", () => {
  expect(clipboardText(`c;${btoa(String.fromCharCode(...new TextEncoder().encode("héllo\nபணி")))}`)).toBe("héllo\nபணி");
  for (const none of ["c;?", "c;", "", "c;%%%", "c;/w=="]) expect(clipboardText(none)).toBe(null);
});
