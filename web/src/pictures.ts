// Pictures that wait in the message box of a chat. They are sent to the PC at once, so sending the message is quick.

import { useSyncExternalStore } from "react";
import { putFile, sentence } from "./files-api";
import type { PcId } from "./proto";
import { hub } from "./state";
import { toast } from "./ui";

export interface Picture {
  id: string;
  /** For the preview. */
  url: string;
  /** On the PC, once it is there. */
  path: string | null;
  stop: AbortController;
}
/** What Claude can look at. */
const KINDS: Record<string, string> = { "image/png": "png", "image/jpeg": "jpg", "image/gif": "gif", "image/webp": "webp" };
export const ACCEPT = Object.keys(KINDS).join();
const LARGEST = 20 << 20;
const MOST = 20;

const all = new Map<string, Picture[]>();
const listeners = new Set<() => void>();
const NONE: Picture[] = [];
function put(chat: string, pictures: Picture[]) {
  if (pictures.length) all.set(chat, pictures);
  else all.delete(chat);
  for (const l of listeners) l();
}
export const picturesOf = (chat: string) => all.get(chat) ?? NONE;
export const usePictures = (chat: string) =>
  useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => picturesOf(chat),
  );

/** Its ending, or `null` after the user was told why it cannot be sent. */
function kindOf(file: File): string | null {
  const kind = KINDS[file.type];
  if (!kind) toast("Claude can only look at PNG, JPEG, GIF and WebP pictures", "err");
  else if (file.size > LARGEST) toast("This picture is larger than 20 MB", "err");
  else return kind;
  return null;
}
const newId = () => `${Date.now()}-${crypto.randomUUID().slice(0, 8)}`;
/** For a terminal, one after the other: `arrived` gets the path of each on the PC. */
export async function sendPictures(pc: PcId, files: File[], arrived: (path: string) => void) {
  const slow = setTimeout(() => toast("Sending the picture…"), 700);
  for (const file of files) {
    const kind = kindOf(file);
    if (!kind) continue;
    await send(pc, `${newId()}.${kind}`, file, new AbortController().signal).then(arrived, (e: unknown) => toast(`The picture did not arrive: ${sentence(e)}`, "err"));
  }
  clearTimeout(slow);
}
export function addPictures(pc: PcId, chat: string, files: File[]) {
  for (const file of files) {
    const kind = kindOf(file);
    if (!kind) continue;
    if (picturesOf(chat).length >= MOST) toast(`${MOST} pictures fit in one message`, "err");
    else {
      const id = newId();
      const p: Picture = { id, url: URL.createObjectURL(file), path: null, stop: new AbortController() };
      put(chat, [...picturesOf(chat), p]);
      send(pc, `${id}.${kind}`, file, p.stop.signal).then(
        (path) => put(chat, picturesOf(chat).map((x) => (x.id === id ? { ...x, path } : x))),
        (e: unknown) => {
          if (p.stop.signal.aborted) return;
          dropPicture(chat, id);
          toast(`The picture did not arrive: ${sentence(e)}`, "err");
        },
      );
    }
  }
}
async function send(pc: PcId, name: string, file: File, signal: AbortSignal): Promise<string> {
  const r = await hub.request(pc, { op: "talk", do: "pictures" });
  if (r.is !== "pictures") throw new Error("the PC gave an unexpected answer");
  return putFile(pc, r.data, name, file, signal);
}
export function dropPicture(chat: string, id: string) {
  const p = picturesOf(chat).find((x) => x.id === id);
  if (!p) return;
  p.stop.abort();
  URL.revokeObjectURL(p.url);
  put(chat, picturesOf(chat).filter((x) => x !== p));
}
/** They now belong to a message that is being sent. */
export function takePictures(chat: string): Picture[] {
  const taken = picturesOf(chat);
  put(chat, []);
  return taken;
}
export const giveBack = (chat: string, pictures: Picture[]) => put(chat, [...pictures, ...picturesOf(chat)]);
