// The address of a screen: `#/PC/screen`, such as `#/fedora/chats`. Without a PC it means the last one.
// The address of a chat: `#/PC/chats/ID`.
// The address of a file: `#/PC/file/home/me/notes.md`.
// The address of a folder: `#/PC/disk/home/me`. A path someone pasted behind it may be that of a file too.
// `#/` with a path behind it, so `#//home/me`, is the same on the last PC.

import { tidy } from "./files";

export interface Address {
  pc: string | null;
  screen: string | null;
  /** An absolute path. */
  file: string | null;
  /** An absolute path. `null` is the home folder. */
  folder: string | null;
  chat: string | null;
}
/** Someone may have pasted a name with a `%` of its own, which stays as it is. */
const loosely = (text: string) =>
  text.replace(/(%[0-9a-f]{2})+/gi, (code) => {
    try {
      return decodeURIComponent(code);
    } catch {
      return code;
    }
  });
export function readAddress(hash: string): Address {
  const parts = hash.replace(/^#\//, "").split("/");
  const isFile = parts.length > 2 && parts[1] === "file";
  const from = parts.length > 1 && parts[0] === "" ? 1 : parts.length > 2 && parts[1] === "disk" ? 2 : 0;
  if (from) return { pc: from === 2 ? loosely(parts[0] ?? "") : null, screen: "disk", file: null, folder: tidy(`/${loosely(parts.slice(from).join("/"))}`), chat: null };
  const chat = parts.length > 2 && parts[1] === "chats" ? (parts[2] ?? null) : null;
  const [last, name] = isFile ? ["disk", parts[0]] : chat ? ["chats", parts[0]] : parts.reverse();
  const at = { pc: null, screen: last || null, file: null, folder: null, chat };
  try {
    return { ...at, pc: name ? decodeURIComponent(name) : null, file: isFile ? `/${parts.slice(2).map(decodeURIComponent).join("/")}` : null };
  } catch {
    return at;
  }
}
export const address = (pc: string | undefined, screen: string) => (pc ? `#/${encodeURIComponent(pc)}/${screen}` : `#/${screen}`);
export const chatAddress = (pc: string, chat: string) => `${address(pc, "chats")}/${chat}`;
const inAddress = (path: string) => path.split("/").map(encodeURIComponent).join("/");
export const fileAddress = (pc: string, path: string) => `#/${encodeURIComponent(pc)}/file${inAddress(path)}`;
export const folderAddress = (pc: string, path: string) => `${address(pc, "disk")}${inAddress(path)}`;
/** Where the hub serves the file itself. */
export const rawAddress = (pcId: string, path: string) => `/api/files/raw/${encodeURIComponent(pcId)}${inAddress(path)}`;
