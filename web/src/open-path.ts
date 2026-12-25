// Opens what a path in a chat names, and finds it when it is written shorter than it is.

import { folderAddress } from "./address";
import { openDoc } from "./docs";
import { type Entry, pathIn, parentOf, nameOf, shown, tidy } from "./files";
import { ask, listAll, sentence } from "./files-api";
import { RequestFailed } from "./hub";
import { endingIn } from "./paths";
import type { PcId } from "./proto";
import { getState, openFile, setLeft, setState } from "./state";
import { shortPath, toast } from "./ui";

/** Names below a folder that contain `text`. `news` gets all of them each time there are more. */
export async function findNames(pc: PcId, folder: string, text: string, news: (hits: Entry[], done: boolean, cut: boolean) => void, wanted: () => boolean) {
  const id = await ask(pc, { do: "search", folder, text, hidden: false }, "id");
  const hits: Entry[] = [];
  while (id !== null) {
    if (!wanted()) return void ask(pc, { do: "stop_search", id }, "done").catch(() => {});
    const f = await ask(pc, { do: "found", id, from: hits.length }, "found");
    if (!f) throw new Error("The search ended early");
    hits.push(...f.hits);
    if (wanted()) news([...hits], f.done, f.cut);
    if (f.done) return;
  }
}

async function kindAt(pc: PcId, path: string): Promise<Entry["kind"] | null> {
  if (path === "/") return "folder";
  try {
    const beside = await listAll(pc, parentOf(path), () => {}, () => true);
    return beside?.entries.find((e) => e.name === nameOf(path))?.kind ?? null;
  } catch (e) {
    if (e instanceof RequestFailed && e.error.code === "offline") throw e;
    return null;
  }
}

/** The files of the chat with this text in the search field. */
export function findFile(pc: PcId, cwd: string, text: string) {
  setState({ seek: { pc, cwd, text } });
  if (getState().phone) dispatchEvent(new CustomEvent("deskroost-part", { detail: "files" }));
  else setLeft("files");
}

/** Somebody waits for it, so it does not look through a whole disk. */
const LONGEST = 5_000;
/** A file opens beside the chat, a folder on the Disk screen. A path that is not there is looked for below `cwd`. */
export async function openPath(pc: PcId, cwd: string, text: string): Promise<boolean> {
  // Another chat or screen may be in view by the time the PC has answered.
  const { chat, screen } = getState();
  const here = () => getState().pc === pc && getState().chat === chat && getState().screen === screen;
  const show = (path: string, kind: Entry["kind"]) => {
    if (!here()) return false;
    if (kind === "folder") location.hash = folderAddress(getState().pcs.find((p) => p.id === pc)?.name ?? "", path);
    else if (kind !== "file") toast(`${shown(nameOf(path))} cannot be shown`, "err");
    else if (getState().phone) openFile(path);
    else openDoc(path, "file");
    return kind === "folder" || kind === "file";
  };
  try {
    const home = text.startsWith("~") ? ((await ask(pc, { do: "places" }, "places"))?.home ?? null) : null;
    const path = pathIn(text, cwd, home) ?? tidy(`${cwd}/${text}`);
    const kind = await kindAt(pc, path);
    if (kind) return show(path, kind);
    const tail = tidy(text).slice(1);
    if (/^[~/]/.test(text) || !tail) {
      toast(`${shown(text)} is not there`, "err");
      return false;
    }
    const until = Date.now() + LONGEST;
    let hits: Entry[] = [];
    await findNames(pc, cwd, nameOf(tail), (all) => (hits = all), () => here() && Date.now() < until);
    if (!here()) return false;
    const found = endingIn(hits, tail);
    const only = found.length === 1 ? found[0] : undefined;
    if (only) return show(tidy(`${cwd}/${only.name}`), only.kind);
    if (found.length) findFile(pc, cwd, tail);
    else toast(`${shown(tail)} is not in ${shortPath(cwd)}`, "err");
  } catch (e) {
    toast(sentence(e), "err");
  }
  return false;
}
