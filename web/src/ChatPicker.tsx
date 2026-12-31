// Left in an empty message box: the other chats of this folder. Left once more: those of all folders.
// In a terminal the key belongs to Claude Code, which has a list of its own.

import { useEffect, useRef, useState } from "react";
import { folderOf, inFolder, pickChats } from "./chat-order";
import { lastUse } from "./naps";
import { isFolded } from "./sleep";
import { chatsInOrder, showChat, useApp, usePcData } from "./state";
import { chatName, Dialog, DialogHead, folderName, MARK_TEXT, markOf, Segments, shortPath, StateMark } from "./ui";

export function ChatPicker(p: { here: string | null; cwd: string; onClose(): void }) {
  const { here, onClose } = p;
  const data = usePcData();
  const phone = useApp((s) => s.phone);
  const order = useApp((s) => s.look.chatOrder);
  const seats = useApp((s) => s.seats[s.pc ?? ""]);
  const [every, setEvery] = useState(false);
  const list = useRef<HTMLDivElement>(null);
  const now = Date.now();
  const all = chatsInOrder(data).filter((c) => c.id);
  const folded = (asleep: boolean) => all.filter((c) => isFolded(c, now) === asleep);
  const chats = [...pickChats(folded(false), order, false, here, now, seats), ...pickChats(folded(true), "used", false, null, now)];
  const folder = folderOf(p.cwd);
  const near = chats.filter((c) => inFolder(c, folder));
  const shown = every ? chats : near;
  const first = shown.find((c) => c.id !== here) ?? shown[0];
  const title = every ? "Chats in all folders" : `Chats in ${folderName(folder)}`;
  useEffect(() => list.current?.querySelector<HTMLElement>("[data-first]")?.focus(), [every]);
  return (
    <Dialog kind={phone ? "pop" : "dlg"} label="Go to another chat" className="cpick" onClose={onClose}>
      <div
        className="cpin"
        onKeyDown={(e) => {
          if (e.key === "ArrowLeft") setEvery(!every);
          else if (e.key === "ArrowRight" && list.current?.contains(e.target as Node)) (e.target as HTMLElement).click();
          else return;
          e.preventDefault();
        }}
      >
        <DialogHead title={title} onClose={onClose} />
        <Segments
          label="Which chats"
          value={every ? "all" : "folder"}
          options={[
            ["folder", `This folder ${near.length}`],
            ["all", `All folders ${chats.length}`],
          ]}
          onChange={(v) => setEvery(v === "all")}
        />
        <div className="list" data-menu ref={list}>
          {shown.map((c) => (
            <button
              className="li"
              key={c.id}
              data-first={c === first || undefined}
              aria-current={c.id === here}
              onClick={() => {
                onClose();
                if (c.id !== here) showChat(c);
              }}
            >
              <StateMark state={markOf(c)} label={false} />
              <span className="two grow">
                <b className={`ell ${c.state === "waiting" ? "c-amber" : ""}`}>{chatName(c)}</b>
                <small className="ell">{shortPath(c.cwd)}</small>
              </span>
              <small className="cpst">
                {c.id === here ? "in view" : MARK_TEXT[markOf(c)]}
                <time>{lastUse(c)}</time>
              </small>
            </button>
          ))}
          {!shown.some((c) => c.id !== here) && <p className="cpnone">No other chat {every ? "is open" : "in this folder"}.</p>}
        </div>
        {!phone && (
          <div className="palkeys">
            <span>
              <kbd>↑</kbd> <kbd>↓</kbd> choose
            </span>
            <span>
              <kbd>Enter</kbd> open
            </span>
            <span>
              <kbd>←</kbd> {every ? "this folder" : "all folders"}
            </span>
            <span>
              <kbd>Esc</kbd> back
            </span>
          </div>
        )}
      </div>
    </Dialog>
  );
}
