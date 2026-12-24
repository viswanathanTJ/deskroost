// Finds text in the messages of a chat that are loaded.

import { useEffect, useRef, useState } from "react";
import { toBox } from "../focus";
import { Icon } from "../ui";

function rangesOf(root: Element, wanted: string): Range[] {
  const out: Range[] = [];
  const want = wanted.toLowerCase();
  if (!want) return out;
  const walk = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  for (let n = walk.nextNode(); n; n = walk.nextNode()) {
    const text = (n.nodeValue ?? "").toLowerCase();
    // Some letters are longer in lower case, and the places would be wrong then.
    if (text.length !== n.nodeValue?.length || !n.parentElement?.checkVisibility()) continue;
    for (let i = text.indexOf(want); i >= 0; i = text.indexOf(want, i + want.length)) {
      const r = document.createRange();
      r.setStart(n, i);
      r.setEnd(n, i + want.length);
      out.push(r);
    }
  }
  return out;
}
/** Older browsers only scroll there. */
function mark(all: Range[], now: Range | undefined) {
  if (!("highlights" in CSS)) return;
  CSS.highlights.delete("found");
  CSS.highlights.delete("found-now");
  if (all.length) CSS.highlights.set("found", new Highlight(...all));
  if (now) CSS.highlights.set("found-now", new Highlight(now));
}

export function ChatFind() {
  // Counts up, so that the key works again while it is open.
  const [open, setOpen] = useState(0);
  const [text, setText] = useState("");
  const [at, setAt] = useState({ n: 0, of: 0 });
  const field = useRef<HTMLInputElement>(null);
  const place = useRef(0);
  useEffect(() => {
    const show = () => setOpen((n) => n + 1);
    addEventListener("deskroost-find", show);
    return () => {
      removeEventListener("deskroost-find", show);
      mark([], undefined);
    };
  }, []);
  useEffect(() => {
    field.current?.focus();
    field.current?.select();
  }, [open]);
  /** Counted from the newest. */
  const go = (wanted: string, n: number) => {
    const root = document.querySelector(".tmsgs");
    const all = root ? rangesOf(root, wanted) : [];
    const next = all.length ? (n + all.length) % all.length : 0;
    const hit = all[all.length - 1 - next];
    place.current = next;
    setAt({ n: all.length ? all.length - next : 0, of: all.length });
    mark(all, hit);
    hit?.startContainer.parentElement?.scrollIntoView({ block: "center" });
  };
  const close = () => {
    setOpen(0);
    mark([], undefined);
    toBox();
  };
  if (!open) return null;
  return (
    <div className="find" role="search">
      <input
        ref={field}
        value={text}
        placeholder="Find in this chat"
        aria-label="Find in the loaded messages"
        onChange={(e) => {
          setText(e.target.value);
          go(e.target.value, 0);
        }}
        onKeyDown={(e) => {
          if (e.key === "Enter" || e.key === "ArrowUp" || e.key === "ArrowDown") {
            e.preventDefault();
            go(text, place.current + (e.key === "ArrowDown" || (e.key === "Enter" && e.shiftKey) ? -1 : 1));
          } else if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            close();
          }
        }}
      />
      <span className="mut num" role="status">
        {text ? `${at.n}/${at.of}` : ""}
      </span>
      <button className="btn ghost icon" aria-label="Older" title="Older (Enter)" onClick={() => go(text, place.current + 1)}>
        <Icon name="up" />
      </button>
      <button className="btn ghost icon" aria-label="Newer" title="Newer (Shift+Enter)" onClick={() => go(text, place.current - 1)}>
        <Icon name="down" />
      </button>
      <button className="btn ghost icon" aria-label="Close" title="Close (Esc)" onClick={close}>
        <Icon name="x" />
      </button>
    </div>
  );
}
