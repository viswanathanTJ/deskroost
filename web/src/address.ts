// The address of a screen: `#/PC/screen`, such as `#/fedora/chats`. Without a PC it means the last one.
// The address of a chat: `#/PC/chats/ID`.
// The address of a file: `#/PC/file/home/me/notes.md`.

export interface Address {
  pc: string | null;
  screen: string | null;
  /** An absolute path. */
  file: string | null;
  chat: string | null;
}
export function readAddress(hash: string): Address {
  const parts = hash.replace(/^#\//, "").split("/");
  const isFile = parts.length > 2 && parts[1] === "file";
  const chat = parts.length > 2 && parts[1] === "chats" ? (parts[2] ?? null) : null;
  const [last, name] = isFile ? ["disk", parts[0]] : chat ? ["chats", parts[0]] : parts.reverse();
  const at = { pc: null, screen: last || null, file: null, chat };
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
/** Where the hub serves the file itself. */
export const rawAddress = (pcId: string, path: string) => `/api/files/raw/${encodeURIComponent(pcId)}${inAddress(path)}`;
