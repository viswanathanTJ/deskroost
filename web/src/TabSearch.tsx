// Ctrl+0: all tabs of this PC, terminals and chats together, the last used first.

import { useEffect, useMemo, useRef, useState } from "react";
import { openTab, tabInView, usedTabs } from "./keys";
import { inOrder, matches } from "./recent";
import { chatOf, tabName } from "./Tabs";
import { terminalTabs, useApp, usePcData } from "./state";
import { markOf, Dialog, focusFirst, Icon, MARK_TEXT, shortPath, StateMark } from "./ui";

export function TabSearch({ onClose }: { onClose(): void }) {
  const { tmux, chats } = usePcData();
  const phone = useApp((s) => s.phone);
  const onChats = useApp((s) => s.screen === "chats");
  // The order stays while it is open.
  const [{ used, here }] = useState(() => ({ used: usedTabs(), here: tabInView() }));
  const [query, setQuery] = useState("");
  /** By name, so that a tab that comes or goes does not move the choice to another one. */
  const [chosen, setChosen] = useState<string | null>(null);
  const list = useRef<HTMLDivElement>(null);
  const all = useMemo(() => {
    const tabs = terminalTabs().map((w, i) => {
      const chat = chatOf(w, chats);
      const name = tabName(w, chat);
      const cwd = shortPath((w.panes.find((p) => p.active) ?? w.panes[0])?.cwd ?? "");
      const state = chat ? MARK_TEXT[markOf(chat)] : "terminal";
      const text = `${i + 1} ${name} ${w.name} ${cwd} ${chat ? "chat" : ""} ${state} ${w.panes.map((p) => p.command).join(" ")}`;
      return { id: w.id, n: i + 1, name, cwd, chat, state, text };
    });
    return inOrder(tabs, used, here);
  }, [tmux, chats, used, here]);
  const found = all.filter((t) => matches(t.text, query));
  const at = Math.max(0, found.findIndex((t) => t.id === chosen));
  useEffect(() => {
    list.current?.children[at]?.scrollIntoView({ block: "nearest" });
  }, [at]);
  const step = (by: number) => setChosen(found[(at + by + found.length) % found.length]?.id ?? null);
  const open = (id: string | undefined, other: boolean) => {
    if (!id) return;
    onClose();
    openTab(id, other);
  };
  return (
    <Dialog kind="pal" label="Search tabs" onClose={onClose}>
      <div className="palin">
        <Icon name="search" />
        <input
          ref={focusFirst}
          role="combobox"
          aria-expanded
          aria-controls="tabl"
          aria-activedescendant={found[at] ? `tab-${at}` : undefined}
          aria-label="Search tabs"
          placeholder="Tab name, number, folder or state"
          autoComplete="off"
          spellCheck={false}
          value={query}
          onChange={(e) => {
            setQuery(e.target.value);
            setChosen(null);
          }}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing) return;
            if (e.key === "ArrowDown") step(1);
            else if (e.key === "ArrowUp") step(-1);
            else if (e.key === "Enter") open(found[at]?.id, e.ctrlKey);
            else return;
            e.preventDefault();
          }}
        />
        <button className="btn ghost icon only-p" aria-label="Close" onClick={onClose}>
          <Icon name="x" />
        </button>
      </div>
      <div className="pall" id="tabl" role="listbox" aria-label="Tabs" ref={list}>
        {found.map((t, i) => (
          <button key={t.id} id={`tab-${i}`} className="pali tabi" role="option" aria-selected={i === at} tabIndex={-1} onClick={(e) => open(t.id, e.ctrlKey)}>
            <span className="tlnum num">{t.n}</span>
            {t.chat ? <StateMark state={markOf(t.chat)} label={false} /> : <Icon name="term" />}
            <span className="ell">{t.name}</span>
            <small className="mono ell grow">{t.cwd}</small>
            <small className={t.chat?.state === "waiting" ? "c-amber" : ""}>{t.id === here ? "in view" : t.state}</small>
          </button>
        ))}
        {!found.length && <div className="empty">{all.length ? "No tab matches." : "No tabs are open on this PC."}</div>}
      </div>
      {!phone && (
        <div className="palkeys">
          <span>
            <kbd>Enter</kbd> open
          </span>
          <span>
            <kbd>Ctrl+Enter</kbd> open as {onChats ? "terminal" : "chat"}
          </span>
          <span>
            <kbd>Esc</kbd> close
          </span>
        </div>
      )}
    </Dialog>
  );
}
