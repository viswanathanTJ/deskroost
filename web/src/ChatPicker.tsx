// Left in an empty message box: the chats, as Claude Code shows them in a terminal.

import { pickChats } from "./chat-order";
import { lastUse } from "./naps";
import { isFolded } from "./sleep";
import { chatsInOrder, showChat, useApp, usePcData } from "./state";
import { chatName, Dialog, DialogHead, focusFirst, MARK_TEXT, markOf, shortPath, StateMark } from "./ui";

export function ChatPicker({ here, onClose }: { here: string; onClose(): void }) {
  const data = usePcData();
  const phone = useApp((s) => s.phone);
  const order = useApp((s) => s.look.chatOrder);
  const seats = useApp((s) => s.seats[s.pc ?? ""]);
  const now = Date.now();
  const all = chatsInOrder(data).filter((c) => c.id);
  const folded = (asleep: boolean) => all.filter((c) => isFolded(c, now) === asleep);
  const chats = [...pickChats(folded(false), order, false, here, now, seats), ...pickChats(folded(true), "used", false, null, now)];
  const first = chats.find((c) => c.id !== here);
  return (
    <Dialog kind={phone ? "pop" : "dlg"} label="Go to another chat" className="cpick" onClose={onClose}>
      <DialogHead title="Go to another chat" onClose={onClose} />
      <div
        className="list"
        data-menu
        onKeyDown={(e) => {
          if (e.key === "ArrowLeft") onClose();
          else if (e.key === "ArrowRight") (e.target as HTMLElement).click();
          else return;
          e.preventDefault();
        }}
      >
        {chats.map((c) => (
          <button
            className="li"
            key={c.id}
            ref={c === first ? focusFirst : undefined}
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
            <kbd>←</kbd> back
          </span>
        </div>
      )}
    </Dialog>
  );
}
