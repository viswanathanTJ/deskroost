// Puts the keyboard into a part of the chat, also when that part is still being drawn or lies under another one.

import { docsNow, growDoc, hideDoc, mention } from "./docs";
import { dockNow, setDock } from "./docks";
import { toast } from "./ui";

const BOX = ".tbox textarea";
/** Below this width a file lies over the messages. As in chat.css. */
export const NARROW = 820;

function into(selector: string): boolean {
  const el = document.querySelector<HTMLElement>(selector);
  el?.focus();
  // What lies under another part cannot have the keyboard.
  return !!el && document.activeElement === el;
}
/** The first of them that is there, as soon as one is: drawn first, and its rows may still come from the PC. */
export function later(...selectors: string[]) {
  const until = Date.now() + 1500;
  const look = () => {
    if (!selectors.some(into) && Date.now() < until) setTimeout(look, 30);
  };
  setTimeout(look, 30);
}
/** Takes away what lies over the messages. */
function uncover() {
  const dock = dockNow();
  if (dock.open && dock.large) setDock({ large: false });
  const doc = document.querySelector<HTMLElement>(".tdoc");
  if (!doc || getComputedStyle(doc).position !== "absolute") return;
  if (docsNow().large && (doc.parentElement?.clientWidth ?? 0) >= NARROW) growDoc();
  else hideDoc();
}
export function toBox() {
  uncover();
  if (!into(BOX) && document.querySelector(BOX)) later(BOX);
}
/** Puts the file into the message. */
export function tellClaude(path: string, cwd: string) {
  if (!document.querySelector(BOX)) return toast("This chat is not running, so there is no message to put it in");
  if (mention(path, cwd)) toBox();
}
