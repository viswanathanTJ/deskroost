// The cards for `news.ts`: a tap opens the chat, a swipe takes the card away.

import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import type { News } from "./news";
import { allNews, dropNews, onNews, openNews } from "./news-shown";
import { useApp } from "./state";
import { chatName, Icon } from "./ui";

const MOST = 3;
/** One that has finished goes by itself. A question stays until it is answered or swiped away. */
const FINISHED_MS = 10_000;
const START = 8;
const FAR = 80;
/** Pixels per millisecond. */
const FAST = 0.5;

export function NewsCards() {
  const all = useSyncExternalStore(onNews, allNews);
  return all.slice(-MOST).map((n) => <Card key={n.id} news={n} />);
}

function Card({ news }: { news: News }) {
  const { id, chat } = news;
  const pc = useApp((s) => (s.pcs.length > 1 ? s.pcs.find((p) => p.id === news.pc)?.name : undefined));
  const waits = chat.state === "waiting";
  const [held, setHeld] = useState(false);
  const [away, setAway] = useState(document.hidden);
  const [by, setBy] = useState(0);
  const from = useRef<{ x: number; y: number; time: number; moves: boolean } | null>(null);
  /** The click after a swipe is not a tap. */
  const swiped = useRef(false);

  useEffect(() => {
    const look = () => setAway(document.hidden);
    document.addEventListener("visibilitychange", look);
    return () => document.removeEventListener("visibilitychange", look);
  }, []);
  useEffect(() => {
    if (waits || held || away) return;
    const t = setTimeout(() => dropNews(id), FINISHED_MS);
    return () => clearTimeout(t);
  }, [id, waits, held, away]);

  const end = (e: React.PointerEvent, cancelled = false) => {
    const f = from.current;
    from.current = null;
    if (e.pointerType !== "mouse") setHeld(false);
    if (!f?.moves) return;
    const dx = e.clientX - f.x;
    const fast = Math.abs(dx) / Math.max(1, e.timeStamp - f.time) > FAST;
    if (!cancelled && (Math.abs(dx) > FAR || (fast && Math.abs(dx) > START * 3))) dropNews(id);
    else setBy(0);
  };
  return (
    <div
      className={`toast news ${waits ? "wait" : "ok"} ${by ? "moves" : ""}`}
      style={by ? { transform: `translateX(${by}px)`, opacity: Math.max(0.2, 1 - Math.abs(by) / 300) } : undefined}
      onPointerDown={(e) => {
        swiped.current = false;
        if (!e.isPrimary || e.button) return;
        setHeld(true);
        from.current = { x: e.clientX, y: e.clientY, time: e.timeStamp, moves: false };
      }}
      onPointerMove={(e) => {
        const f = from.current;
        if (!f) return;
        const dx = e.clientX - f.x;
        if (!f.moves) {
          if (Math.abs(dx) < START || Math.abs(dx) < Math.abs(e.clientY - f.y)) return;
          f.moves = swiped.current = true;
          e.currentTarget.setPointerCapture(e.pointerId);
        }
        setBy(dx);
      }}
      onPointerUp={end}
      onPointerCancel={(e) => end(e, true)}
      onPointerEnter={(e) => e.pointerType === "mouse" && setHeld(true)}
      onPointerLeave={(e) => e.pointerType === "mouse" && !from.current && setHeld(false)}
      onFocus={() => setHeld(true)}
      onBlur={() => setHeld(false)}
    >
      <button
        className="grow"
        title="Open this chat"
        onClick={() => {
          if (swiped.current) return;
          dropNews(id);
          openNews(news);
        }}
      >
        <b className="ell">{chatName(chat)}</b>
        <small className="ell">
          {waits ? "Needs your answer" : chat.background ? "Finished, background commands still run" : "Finished"}
          {pc && ` · ${pc}`}
        </small>
      </button>
      <button className="btn ghost icon" aria-label="Dismiss" title="Dismiss" onClick={() => dropNews(id)}>
        <Icon name="x" />
      </button>
    </div>
  );
}
