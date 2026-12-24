import { useEffect, useRef, useState } from "react";
import { useApp } from "./state";
import { Icon } from "./ui";

const scriptOf = (html: string) => /assets\/index-[\w-]+\.js/.exec(html)?.[0] ?? null;

/** A tab stays open for days, so it has to say that the hub has a newer page. A reload could lose text, so it asks. */
export function Update() {
  const online = useApp((s) => s.link === "online");
  const [found, setFound] = useState<string | null>(null);
  /** Not wanted now. The next version is announced again. */
  const later = useRef<string | null>(null);
  useEffect(() => {
    if (!online || found) return;
    const mine = scriptOf(document.head.innerHTML);
    let last = 0;
    const look = async () => {
      if (!mine || document.hidden || Date.now() - last < 30_000) return;
      last = Date.now();
      try {
        const r = await fetch("/", { cache: "no-store" });
        const now = r.ok ? scriptOf(await r.text()) : null;
        if (!now) last = 0;
        else if (now !== mine && now !== later.current) setFound(now);
      } catch {
        // The hub may be starting. The next round looks again.
        last = 0;
      }
    };
    void look();
    const timer = setInterval(look, 60_000);
    document.addEventListener("visibilitychange", look);
    return () => {
      clearInterval(timer);
      document.removeEventListener("visibilitychange", look);
    };
  }, [online, found]);
  if (!found) return null;
  return (
    <div id="update" role="status">
      <span>A new version of DeskRoost is ready.</span>
      <button className="btn pri" onClick={() => location.reload()}>
        Reload
      </button>
      <button className="btn ghost icon" aria-label="Later" title="Later" onClick={() => {
          later.current = found;
          setFound(null);
        }}>
        <Icon name="x" />
      </button>
    </div>
  );
}
