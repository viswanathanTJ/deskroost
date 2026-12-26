import { type DragEvent, useEffect, useMemo, useRef, useState } from "react";
import { crumbs, type Entry, type Folder, type Found, isHidden, isIn, items, join, nameOf, parentOf, pathIn, type Places, shown, type Sort, sorted } from "../../files";
import { ask, copyLink, copyText, download, listAll, sentence, upload } from "../../files-api";
import type { DriveSample } from "../../proto";
import { newTab } from "../../keys";
import { folderIsFile, openFile, go as openScreen, setState, useApp, useCurrentPc, usePcData } from "../../state";
import { bytes, Dialog, DialogHead, Icon, level, toast } from "../../ui";
import type { DiskTab } from "../Disk";
import { type Action, DeleteDialog, Menu, NameDialog, TargetDialog } from "./browse-dialogs";
import { useUploads, Work } from "./browse-jobs";
import { FileList, type Point } from "./browse-list";
import "./browse.css";

type Open =
  | { is: "menu"; title: string; at: Point; actions: Action[] }
  | { is: "new" }
  | { is: "rename"; entry: Entry }
  | { is: "delete"; chosen: Entry[] }
  | { is: "target"; move: boolean; chosen: Entry[] }
  | { is: "places" };

interface Look {
  sort: Sort;
  hidden: boolean;
}
const KEPT = "deskroost-browse";
function readLook(): Look {
  const usual: Look = { sort: { key: "name", down: false }, hidden: false };
  try {
    return { ...usual, ...(JSON.parse(localStorage.getItem(KEPT) ?? "{}") as Partial<Look>) };
  } catch {
    return usual;
  }
}

interface Search {
  text: string;
  folder: string;
  hits: Entry[];
  lookedAt: number;
  done: boolean;
  cut: boolean;
  /** Ended early, by the user or an error: not everything was looked at. */
  stopped: boolean;
}
const NO_JOBS: never[] = [];
/** Each is a download of its own in the browser. */
const MOST_DOWNLOADS = 50;

export function Browse({ place, setPlace }: DiskTab) {
  const current = useCurrentPc();
  const phone = useApp((s) => s.phone);
  const { files, sample } = usePcData();
  const pc = current?.id ?? "";
  const online = current?.online ?? false;
  const jobs = files?.jobs ?? NO_JOBS;
  const uploads = useUploads();

  const [places, setPlaces] = useState<Places | null>(null);
  const [folder, setFolder] = useState<Folder | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [progress, setProgress] = useState<string | null>(null);
  const [again, setAgain] = useState(0);
  const [look, setLookNow] = useState(readLook);
  const [filter, setFilter] = useState("");
  const [search, setSearch] = useState<Search | null>(null);
  const [at, setAt] = useState<string | null>(null);
  const [open, setOpen] = useState<Open | null>(null);
  const [dropping, setDropping] = useState(false);
  const picker = useRef<HTMLInputElement>(null);
  const field = useRef<HTMLInputElement>(null);
  /** Selected as soon as it is listed: a new folder, or the folder we came from. */
  const reveal = useRef<{ name: string; select: boolean } | null>(null);

  const setLook = (change: Partial<Look>) => {
    const next = { ...look, ...change };
    setLookNow(next);
    try {
      localStorage.setItem(KEPT, JSON.stringify(next));
    } catch {
      // Private mode. The choice lasts until the page closes.
    }
  };
  const refresh = () => setAgain((n) => n + 1);
  const failed = (e: unknown) => toast(sentence(e), "err");

  // ---------------------------------------------------------- loading

  const wanted = place.folder;
  const before = useRef(wanted);
  useEffect(() => {
    const from = before.current ?? places?.home;
    before.current = wanted;
    // Also after the back button, which does not come through `go`.
    if (!reveal.current && from && from !== wanted && parentOf(from) === (wanted ?? places?.home)) reveal.current = { name: nameOf(from), select: false };
    setFilter("");
    setSearch(null);
    setAt(null);
    setOpen(null);
  }, [wanted]);
  useEffect(() => {
    if (!pc || !online) return;
    let here = true;
    // The old rows stay while the same folder is read again.
    if (folder && folder.path !== (wanted ?? places?.home)) setFolder(null);
    setProblem(null);
    listAll(pc, wanted, (n, of) => setProgress(`${n.toLocaleString("en")} of ${of.toLocaleString("en")}`), () => here).then(
      (f) => {
        if (!here || !f) return;
        setFolder(f);
        setProgress(null);
        const r = reveal.current;
        reveal.current = null;
        if (r && f.entries.some((e) => e.name === r.name)) {
          setAt(r.name);
          if (r.select) setPlace({ folder: wanted, selected: [r.name] });
        }
        const focused = document.activeElement;
        if (!getPhone() && (!focused || focused === document.body)) document.getElementById("flist")?.focus({ preventScroll: true });
      },
      async (e: unknown) => {
        // A pasted path may be that of a file.
        const beside = here && wanted && wanted !== "/" ? await listAll(pc, parentOf(wanted), () => {}, () => here).catch(() => null) : null;
        if (!here) return;
        if (wanted && beside?.entries.some((x) => x.name === nameOf(wanted) && x.kind === "file")) return folderIsFile(wanted);
        setFolder(null);
        setProgress(null);
        setProblem(sentence(e));
      },
    );
    return () => {
      here = false;
    };
  }, [pc, online, wanted, again]);
  // A file that was asked for from a chat, also when its folder was already in view.
  const asked = useApp((x) => (x.locate?.pc === pc ? x.locate.path : null));
  useEffect(() => {
    if (asked === null || folder?.path !== parentOf(asked)) return;
    setState({ locate: null });
    const name = nameOf(asked);
    if (!folder.entries.some((e) => e.name === name)) return;
    if (isHidden(name)) setLook({ hidden: true });
    setAt(name);
    setPlace({ folder: wanted, selected: [name] });
  }, [asked, folder]);

  // The trash of a drive appears with the first item in it.
  const over = jobs.filter((j) => j.status.is === "done" || j.status.is === "cancelled").map((j) => j.id).join();
  useEffect(() => {
    if (pc && online) ask(pc, { do: "places" }, "places").then(setPlaces, () => {});
  }, [pc, online, over]);

  const uploaded = uploads.filter((u) => u.state === "done").length;
  const settled = useRef(`${over} ${uploaded}`);
  useEffect(() => {
    const now = `${over} ${uploaded}`;
    if (now === settled.current) return;
    settled.current = now;
    const t = setTimeout(refresh, 300);
    return () => clearTimeout(t);
  }, [over, uploaded]);
  useEffect(() => {
    const back = () => document.visibilityState === "visible" && refresh();
    document.addEventListener("visibilitychange", back);
    return () => document.removeEventListener("visibilitychange", back);
  }, []);

  // ---------------------------------------------------------- what is shown

  const path = folder?.path ?? wanted ?? places?.home ?? null;
  const home = places?.home ?? null;
  const go = (to: string, from?: string) => {
    reveal.current = from ? { name: from, select: false } : null;
    setFilter("");
    setSearch(null);
    setAt(null);
    setOpen(null);
    setPlace({ folder: to === home ? null : to, selected: [] });
  };
  const up = () => path && path !== "/" && go(parentOf(path), nameOf(path));

  /** The text in the field is a path, not a name. */
  const asPath = pathIn(filter, path ?? "/", home);
  const openTyped = (text: string): boolean => {
    // The address of a file or folder in DeskRoost, maybe on another PC.
    const link = /^https?:\/\/[^#\s]+(#\/.+)$/.exec(text.trim())?.[1];
    const to = link ? null : pathIn(text, path ?? "/", home);
    if (link) location.hash = link;
    else if (to === null) return false;
    else if (to === path) refresh();
    else go(to);
    setFilter("");
    field.current?.blur();
    return true;
  };

  const entries = useMemo(() => {
    if (search) return sorted(search.hits, look.sort);
    const text = asPath ? "" : filter.toLowerCase();
    const some = folder?.entries.filter((e) => (look.hidden || !isHidden(e.name)) && (!text || shown(e.name).toLowerCase().includes(text)));
    return sorted(some ?? [], look.sort);
  }, [folder, search, filter, asPath, look]);
  // Only what is on the screen, so nothing unseen is ever deleted.
  const chosen = useMemo(() => {
    const names = new Set(place.selected);
    return entries.filter((e) => names.has(e.name));
  }, [entries, place.selected]);
  const selected = useMemo(() => new Set(chosen.map((e) => e.name)), [chosen]);
  const index = useMemo(() => (at === null ? -1 : entries.findIndex((e) => e.name === at)), [entries, at]);
  const row = index < 0 && entries.length ? 0 : index;
  const select = (names: string[]) => setPlace({ folder: place.folder, selected: names });
  const pathsOf = (list: Entry[]) => list.map((e) => join(path ?? "/", e.name));

  // ---------------------------------------------------------- search

  const searching = search && !search.done ? `${search.folder}\n${search.text}` : null;
  useEffect(() => {
    if (!searching || !search) return;
    let here = true;
    let id: number | null = null;
    const stop = () => {
      if (id !== null) void ask(pc, { do: "stop_search", id }, "done").catch(() => {});
      id = null;
    };
    const run = async () => {
      id = await ask(pc, { do: "search", folder: search.folder, text: search.text, hidden: look.hidden }, "id");
      const hits: Entry[] = [];
      while (id !== null && here) {
        const f: Found | null = await ask(pc, { do: "found", id, from: hits.length }, "found");
        if (!here) break;
        if (!f) throw new Error("The search ended early");
        hits.push(...f.hits);
        if (f.done) id = null;
        setSearch((s) => s && { ...s, hits: [...hits], lookedAt: f.looked_at, done: f.done, cut: f.cut });
      }
      if (!here) stop();
    };
    run().catch((e: unknown) => {
      if (!here) return;
      failed(e);
      setSearch((s) => s && { ...s, done: true, stopped: true });
    });
    return () => {
      here = false;
      stop();
    };
  }, [searching]);
  const startSearch = () => {
    if (!filter.trim() || !path) return;
    select([]);
    setAt(null);
    setSearch({ text: filter.trim(), folder: path, hits: [], lookedAt: 0, done: false, cut: false, stopped: false });
  };
  const endSearch = () => {
    select([]);
    setSearch(null);
  };

  // ---------------------------------------------------------- actions

  const start = (req: Parameters<typeof ask>[1]) => {
    select([]);
    ask(pc, req, "id").catch(failed);
  };
  const get = (list: Entry[]) => {
    const some = list.filter((e) => e.kind === "file");
    if (some.length > MOST_DOWNLOADS) return toast(`Choose at most ${MOST_DOWNLOADS} files to download at once`, "err");
    if (some.length < list.length) toast("Folders cannot be downloaded yet, so only the files are.");
    download(pc, pathsOf(some)).catch(failed);
  };
  const actionsFor = (list: Entry[]): Action[] => {
    const one = list.length === 1 ? list[0] : undefined;
    return [
      ...(one?.kind === "folder" ? [{ icon: "folder", text: "Open", run: () => go(join(path ?? "/", one.name)) }] : []),
      ...(one?.kind === "file"
        ? [
            { icon: "file", text: "Preview", run: () => preview(one) },
          ]
        : []),
      ...(one
        ? [
            { icon: "link", text: "Copy link", run: () => copyLink(current?.name ?? "", join(path ?? "/", one.name), one.kind === "folder") },
            { icon: "clip", text: "Copy path", run: () => copyPath(join(path ?? "/", one.name)) },
          ]
        : []),
      ...(one && search ? [{ icon: "search", text: "Show in its folder", run: () => showInFolder(one) }] : []),
      ...(list.some((e) => e.kind === "file") ? [{ icon: "down", text: "Download", run: () => get(list) }] : []),
      ...(one ? [{ icon: "edit", text: "Rename", run: () => setOpen({ is: "rename", entry: one }) }] : []),
      { icon: "copy", text: "Copy to…", run: () => setOpen({ is: "target", move: false, chosen: list }) },
      { icon: "swap", text: "Move to…", run: () => setOpen({ is: "target", move: true, chosen: list }) },
      { icon: "trash", text: "Delete…", danger: true, run: () => setOpen({ is: "delete", chosen: list }) },
    ];
  };
  const copyPath = (p: string) => void copyText(p).then((ok) => ok && toast("Path copied"));
  const showInFolder = (e: Entry) => {
    const full = join(path ?? "/", e.name);
    if (isHidden(e.name)) setLook({ hidden: true });
    go(parentOf(full));
    reveal.current = { name: nameOf(full), select: true };
    if (parentOf(full) === path) refresh();
  };
  const menuFor = (e: Entry, point: Point) => {
    const list = selected.has(e.name) ? chosen : [e];
    // On a phone a selection changes what the next tap does.
    if (!selected.has(e.name) && !phone) select([e.name]);
    setAt(e.name);
    setOpen({ is: "menu", title: list.length === 1 ? shown(nameOf(e.name)) : items(list.length), at: point, actions: actionsFor(list) });
  };
  const preview = (e: Entry) =>
    openFile(
      join(path ?? "/", e.name),
      pathsOf(entries.filter((x) => x.kind === "file")),
    );
  const openEntry = (e: Entry, point: Point) => {
    if (e.kind === "folder") go(join(path ?? "/", e.name));
    else if (e.kind === "file") preview(e);
    else menuFor(e, point);
  };
  const acted = () => (chosen.length ? chosen : entries[row] ? [entries[row]] : []);
  const send = (list: File[]) => {
    if (!list.length || !folder) return;
    if (!folder.writable) return toast("You may not write to this folder", "err");
    upload(pc, folder.path, list);
  };
  const drop = (e: DragEvent) => {
    e.preventDefault();
    setDropping(false);
    const dropped = [...e.dataTransfer.items].filter((i) => i.kind === "file");
    const folders = dropped.filter((i) => i.webkitGetAsEntry()?.isDirectory).length;
    if (folders) toast("Folders cannot be uploaded yet. Drop the files in them instead.", "err");
    send(dropped.filter((i) => !i.webkitGetAsEntry()?.isDirectory).flatMap((i) => i.getAsFile() ?? []));
  };
  const more = (e: React.MouseEvent) => {
    const r = e.currentTarget.getBoundingClientRect();
    setOpen({
      is: "menu",
      title: "Folder actions",
      at: { x: r.right - 250, y: r.bottom + 6 },
      actions: [
        ...(folder?.writable ? [{ icon: "plus", text: "New folder", run: () => setOpen({ is: "new" }) }] : []),
        { icon: "file", text: look.hidden ? "Hide hidden files" : "Show hidden files", run: () => setLook({ hidden: !look.hidden }) },
        { icon: "check", text: "Select all", run: () => select(entries.map((x) => x.name)) },
        ...(path
          ? [
              { icon: "link", text: "Copy link to this folder", run: () => copyLink(current?.name ?? "", path, true) },
              { icon: "clip", text: "Copy path of this folder", run: () => copyPath(path) },
            ]
          : []),
        { icon: "term", text: "Open terminal here", run: () => void (path && newTab(path).then((made) => made && openScreen("terminal"))) },
        { icon: "refresh", text: "Read the folder again", run: refresh },
      ],
    });
  };

  // ---------------------------------------------------------- places

  const drives = sample?.drives ?? [];
  const drive = path === null ? undefined : drives.filter((d) => isIn(path, d.mount)).sort((a, b) => b.mount.length - a.mount.length)[0];
  const trashName = (t: string) => (t === places?.trash[0] ? "Trash" : `Trash on ${shown(nameOf(parentOf(parentOf(t))) || "/")}`);
  const spots = [...(home ? [{ name: "Home", path: home, icon: "folder" }] : []), ...(places?.trash.map((t) => ({ name: trashName(t), path: t, icon: "trash" })) ?? [])];
  const side = (
    <>
      <h3>Drives on {current?.name}</h3>
      {drives.map((d) => (
        <DriveButton key={d.mount} d={d} on={d === drive} press={() => go(d.mount)} />
      ))}
      <h3>Places</h3>
      {spots.map((s) => (
        <button key={s.path} className={`li ${s.path === path ? "sel" : ""}`} aria-current={s.path === path ? "location" : undefined} onClick={() => go(s.path)}>
          <Icon name={s.icon} className="mut" />
          <span className="ell">{s.name}</span>
        </button>
      ))}
    </>
  );

  // ---------------------------------------------------------- the list's other faces

  const instead = !online ? (
    <div className="empty">{current?.name ?? "This PC"} is offline. Its files appear when it is back.</div>
  ) : problem ? (
    <div className="empty">
      <p>{problem}</p>
      <div className="row brcenter">
        {path !== "/" && path && (
          <button className="btn" onClick={() => up()}>
            Up one folder
          </button>
        )}
        <button className="btn" onClick={refresh}>
          Try again
        </button>
      </div>
    </div>
  ) : search ? (
    entries.length ? null : (
      <div className="empty">{search.stopped ? "Nothing found before the search stopped." : search.done ? `Nothing below this folder has “${search.text}” in its name.` : "Searching…"}</div>
    )
  ) : !folder ? (
    <>
      {[1, 2, 3, 4, 5, 6, 7].map((n) => (
        <div key={n} className="skel" />
      ))}
      <div className="empty" role="status">
        {progress ? `Reading ${progress} items…` : <span className="sr">Loading</span>}
      </div>
    </>
  ) : entries.length ? null : (
    <div className="empty">
      {filter
        ? "Nothing in this folder matches."
        : folder.entries.length
          ? `Only hidden files are here (${folder.entries.length}). Show them from the More menu.`
          : folder.trash
            ? "The trash is empty."
            : "This folder is empty."}
    </div>
  );
  const total = chosen.reduce((n, e) => n + (e.kind === "file" ? e.size : 0), 0);
  const dirs = chosen.filter((e) => e.kind === "folder").length;
  const parts = path === null ? [] : crumbs(path, home);
  const tail = parts.length > 4 ? parts.slice(-3) : parts.slice(1);
  const between = parts.length > 4 ? parts.slice(1, -3) : [];

  return (
    <>
      <div className="shead brtools">
        <nav className="row brcrumbs" aria-label="Folder">
          <button className="btn ghost icon only-p" aria-label="Drives and places" onClick={() => setOpen({ is: "places" })}>
            <Icon name="disk" />
          </button>
          <button className="btn ghost icon" aria-label="Up one folder" title="Up one folder (Backspace)" disabled={!path || path === "/"} onClick={up}>
            <Icon name="back" />
          </button>
          {parts[0] && (
            <button className={`btn ghost ${parts.length > 1 ? "only-d" : ""}`} aria-current={parts.length === 1 ? "location" : undefined} onClick={() => go(parts[0]?.path ?? "/")}>
              {parts[0].name}
            </button>
          )}
          {between.length > 0 && (
            <>
              <span className="mut only-d">›</span>
              <button
                className="btn ghost only-d"
                aria-label="Folders in between"
                onClick={(e) => {
                  const r = e.currentTarget.getBoundingClientRect();
                  setOpen({ is: "menu", title: "Folders", at: { x: r.left, y: r.bottom + 6 }, actions: between.map((c) => ({ icon: "folder", text: c.name, run: () => go(c.path) })) });
                }}
              >
                …
              </button>
            </>
          )}
          {tail.map((c, i) => {
            const last = i === tail.length - 1;
            return (
              <span key={c.path} className={`brcrumb ${last ? "" : "only-d"}`}>
                <span className="mut only-d">›</span>
                <button className="btn ghost" title={shown(c.path)} aria-current={last ? "location" : undefined} onClick={() => go(c.path)}>
                  <bdi className="ell">{c.name}</bdi>
                </button>
              </span>
            );
          })}
        </nav>
        <form
          className="field brsearch"
          role="search"
          onSubmit={(e) => {
            e.preventDefault();
            if (!openTyped(filter)) startSearch();
          }}
        >
          <Icon name="search" />
          <input
            ref={field}
            aria-label="Filter this folder. Enter searches below it, or opens a path."
            placeholder={phone ? "Search or paste a path" : "Filter, search or paste a path"}
            value={filter}
            autoComplete="off"
            enterKeyHint="search"
            onChange={(e) => {
              setFilter(e.target.value);
              if (search) endSearch();
            }}
            onPaste={(e) => {
              const text = e.clipboardData.getData("text/plain");
              // A whole path needs no further key.
              if (!filter && /^\s*["']?(\/|~\/|file:\/\/\/|https?:\/\/[^#\s]+#\/)/.test(text) && openTyped(text)) e.preventDefault();
            }}
            onKeyDown={(e) => {
              if (e.key === "Escape" && filter) {
                setFilter("");
                if (search) endSearch();
              } else if (e.key === "ArrowDown") {
                e.preventDefault();
                document.getElementById("flist")?.focus();
              }
            }}
          />
          {filter && (
            <button
              type="button"
              className="brclear"
              aria-label="Clear"
              onClick={() => {
                setFilter("");
                if (search) endSearch();
                field.current?.focus();
              }}
            >
              <Icon name="x" />
            </button>
          )}
        </form>
        {folder?.writable && !search && (
          <button className="btn pri" onClick={() => picker.current?.click()}>
            <Icon name="up" />
            <span className={phone ? "sr" : ""}>Upload</span>
          </button>
        )}
        <button className="btn icon" aria-label="More folder actions" title="New folder, hidden files, select all" disabled={!folder} onClick={more}>
          <Icon name="more" />
        </button>
        <input
          ref={picker}
          type="file"
          multiple
          hidden
          onChange={(e) => {
            send([...(e.target.files ?? [])]);
            e.target.value = "";
          }}
        />
      </div>
      <div className="dk">
        <div className="dkside">{side}</div>
        <div
          className={`dkmain ${dropping ? "brdrop" : ""}`}
          onDragOver={(e) => {
            if (!e.dataTransfer.types.includes("Files")) return;
            e.preventDefault();
            setDropping(true);
          }}
          onDragLeave={(e) => !e.currentTarget.contains(e.relatedTarget as Node | null) && setDropping(false)}
          onDrop={drop}
        >
          {asPath && !search && (
            <div className="brbar" role="status">
              <span className="grow ell">{shown(asPath)}</span>
              <button className="btn sm" onClick={() => openTyped(filter)}>
                Open
              </button>
            </div>
          )}
          {(search || (filter && !asPath)) && folder && (
            <div className="brbar" role="status">
              {search ? (
                <>
                  <span className="grow">
                    {items(search.hits.length)} with “{search.text}” below this folder
                    {search.cut ? ". There are more, so make the name longer." : search.stopped ? ". Stopped before the end." : search.done ? "." : `, looked at ${search.lookedAt.toLocaleString("en")} so far…`}
                  </span>
                  <button className="btn sm" onClick={() => (search.done ? (setFilter(""), endSearch()) : setSearch({ ...search, done: true, stopped: true }))}>
                    {search.done ? "Back to the folder" : "Stop"}
                  </button>
                </>
              ) : (
                <>
                  <span className="grow">
                    {items(entries.length)} in this folder {entries.length === 1 ? "matches" : "match"}.
                  </span>
                  <button className="btn sm" onClick={startSearch}>
                    Search below this folder
                  </button>
                </>
              )}
            </div>
          )}
          {folder?.cut && !search && <div className="brbar c-amber">This folder is very large. Only the first {folder.total.toLocaleString("en")} items are listed.</div>}
          <FileList
            label={`Files in ${path ? shown(path) : "the home folder"}`}
            entries={instead ? [] : entries}
            selected={selected}
            at={row}
            sort={look.sort}
            setSort={(sort) => setLook({ sort })}
            choose={(i, names) => {
              setAt(entries[i]?.name ?? null);
              if (names) select(names);
            }}
            open={openEntry}
            menu={menuFor}
            up={up}
            rename={() => {
              const [one, other] = acted();
              if (one && !other) setOpen({ is: "rename", entry: one });
            }}
            remove={() => {
              const list = acted();
              if (list.length) setOpen({ is: "delete", chosen: list });
            }}
            instead={instead}
            after={
              folder?.writable && !search && !phone ? (
                <div className="drop">
                  Drop files here to upload · <kbd>↑↓</kbd> move <kbd>Space</kbd> select <kbd>Enter</kbd> open <kbd>Backspace</kbd> up <kbd>F2</kbd> rename <kbd>Del</kbd> delete
                </div>
              ) : null
            }
          />
          <Work pc={pc} jobs={jobs} />
          {chosen.length > 0 && (
            <div className="selbar" role="toolbar" aria-label="Actions for the selection">
              <b>{chosen.length.toLocaleString("en")} selected</b>
              <span className="fg2 num">
                {chosen.length > dirs && bytes(total)}
                {dirs > 0 && `${chosen.length > dirs ? " + " : ""}${dirs.toLocaleString("en")} ${dirs === 1 ? "folder" : "folders"}`}
              </span>
              <span className="grow" />
              {actionsFor(chosen)
                .filter((a) => a.text !== "Open" && a.text !== "Copy path")
                .map((a) => (
                  <button key={a.text} className={`btn ${a.danger ? "dan" : ""}`} title={a.text} onClick={a.run}>
                    <Icon name={a.icon} />
                    <span className={phone ? "sr" : "lb"}>{a.text}</span>
                  </button>
                ))}
              <button className="btn ghost icon" aria-label="Clear the selection" onClick={() => select([])}>
                <Icon name="x" />
              </button>
            </div>
          )}
        </div>
      </div>
      {open?.is === "menu" && <Menu {...open} onClose={() => setOpen(null)} />}
      {open?.is === "places" && (
        <Dialog label="Drives and places" onClose={() => setOpen(null)}>
          <DialogHead title="Drives and places" onClose={() => setOpen(null)} />
          <div className="brside">{side}</div>
        </Dialog>
      )}
      {open?.is === "new" && path && (
        <NameDialog
          title="New folder"
          label="Name"
          button="Create"
          name="New folder"
          folder
          save={async (name) => {
            await ask(pc, { do: "new_folder", folder: path, name }, "path");
            reveal.current = { name, select: true };
            refresh();
          }}
          onClose={() => setOpen(null)}
        />
      )}
      {open?.is === "rename" && path && (
        <NameDialog
          title={`Rename “${shown(nameOf(open.entry.name))}”`}
          label="New name"
          button="Rename"
          name={shown(nameOf(open.entry.name))}
          folder={open.entry.kind === "folder"}
          save={async (name) => {
            const old = open.entry.name;
            await ask(pc, { do: "rename", path: join(path, old), name }, "path");
            const now = old.slice(0, old.length - nameOf(old).length) + name;
            if (search) setSearch({ ...search, hits: search.hits.map((h) => (h.name === old ? { ...h, name: now } : h)) });
            reveal.current = search ? null : { name, select: true };
            refresh();
          }}
          onClose={() => setOpen(null)}
        />
      )}
      {open?.is === "delete" && path && (
        <DeleteDialog
          pc={pc}
          pcName={current?.name ?? "this PC"}
          folder={path}
          chosen={open.chosen}
          trash={folder?.trash ?? false}
          start={(permanent) => {
            start({ do: "delete", paths: pathsOf(open.chosen), permanent });
            if (search) endSearch();
          }}
          onClose={() => setOpen(null)}
        />
      )}
      {open?.is === "target" && path && (
        <TargetDialog
          pc={pc}
          move={open.move}
          chosen={open.chosen}
          from={path}
          home={home}
          places={[...spots.slice(0, 1), ...drives.map((d) => ({ name: shown(d.mount), path: d.mount }))]}
          start={(to) => {
            start({ do: open.move ? "move" : "copy", paths: pathsOf(open.chosen), to });
            if (search && open.move) endSearch();
          }}
          onClose={() => setOpen(null)}
        />
      )}
    </>
  );
}

const getPhone = () => document.documentElement.classList.contains("phone");

function DriveButton({ d, on, press }: { d: DriveSample; on: boolean; press(): void }) {
  const used = d.total ? 1 - d.available / d.total : 0;
  const l = level(used * 100);
  const colour = l === "crit" ? "red" : l === "warn" ? "amber" : "blue";
  return (
    <button className={`drv ${on ? "sel" : ""}`} aria-pressed={on} onClick={press}>
      <span className="row">
        <Icon name="disk" className="mut" />
        <b className="ell grow">{shown(d.mount)}</b>
        <span className={`num c-${colour === "blue" ? "green" : colour}`}>
          {Math.round(used * 100)}%{l === "crit" && " !"}
        </span>
      </span>
      <span className="bar">
        <i style={{ width: `${used * 100}%`, background: `var(--${colour})` }} />
      </span>
      <small>
        {bytes(d.available)} free of {bytes(d.total)}
      </small>
      <small className="ell">
        {d.device} · {d.fs}
      </small>
    </button>
  );
}
