import { useCallback, useEffect, useRef, useState } from "react";
import { ask as askFiles, sentence } from "../../files-api";
import type { Entry, Folder, Scan, State } from "../../space";
import { useApp, useCurrentPc, usePcData } from "../../state";
import { bytes, Dialog, DialogHead, duration, Icon, level, StateMark, toast } from "../../ui";
import type { DiskTab } from "../Disk";
import { DeleteDialog } from "./browse-dialogs";
import { Work } from "./browse-jobs";
import { useAsk } from "./spaceAsk";
import { type Box, inside, join, squarify, type Tile, tiles, trail } from "./spaceMap";
import "./space.css";

export { CleanUp } from "./SpaceClean";

type Tab = DiskTab & { show?(tab: "browse"): void };

export function Analyze(tab: Tab) {
  const { space, sample } = usePcData();
  if (!space) return <div className="empty">Loading…</div>;
  return <Sizes {...tab} space={space} drives={sample?.drives.filter((d) => d.total > 0) ?? []} />;
}

interface Drive {
  mount: string;
  device: string;
  total: number;
  available: number;
}

function Sizes({ place, setPlace, show, space, drives }: Tab & { space: State; drives: Drive[] }) {
  const ask = useAsk();
  const phone = useApp((s) => s.phone);
  const [picking, setPicking] = useState(false);
  const path = place.folder ?? space.home;
  const [known, setKnown] = useState<{ path: string; folder: Folder | null } | null>(null);
  const newest = space.scans.map((s) => `${s.root} ${s.at}`).join("\n");
  const pc = useCurrentPc();
  const jobs = usePcData().files?.jobs ?? NO_JOBS;
  // Whatever they deleted or moved is no longer part of the answer.
  const ended = jobs.filter((j) => j.status.is === "done" || j.status.is === "cancelled").map((j) => j.id).join();
  const [trash, setTrash] = useState<string[]>([]);
  useEffect(() => {
    if (!pc?.online) return;
    askFiles(pc.id, { do: "places" }, "places").then((p) => setTrash(p?.trash ?? []), () => {});
  }, [pc?.id, pc?.online, ended]);
  const [removing, setRemoving] = useState<Entry | null>(null);
  useEffect(() => {
    let on = true;
    void ask({ do: "folder", path }).then((r) => on && r?.is === "folder" && setKnown({ path, folder: r.data }));
    return () => {
      on = false;
    };
  }, [ask, path, newest, ended]);

  // The last folder stays on the screen until the next one is there.
  const folder = known?.folder ?? null;
  const current = known?.path === path;
  const open = (to: string) => setPlace({ folder: to === space.home ? null : to, selected: [] });
  const drive = drives.filter((d) => inside(d.mount, path)).sort((a, b) => b.mount.length - a.mount.length)[0];
  const root = current && folder ? folder.scan.root : inside(space.home, path) ? space.home : (drive?.mount ?? "/");
  const scan = (at: string) => void ask({ do: "scan", path: at });
  const places = (
    <Places
      drives={drives}
      space={space}
      path={path}
      open={(to) => {
        open(to);
        setPicking(false);
      }}
    />
  );
  return (
    <div className="dk">
      <div className="dkside">{places}</div>
      <div className="dkmain">
        <nav className="row spcrumbs" aria-label="Folder">
          {phone && (
            <button className="btn ghost icon" aria-label="Choose a drive or place" onClick={() => setPicking(true)}>
              <Icon name="disk" />
            </button>
          )}
          {trail(root, path).map((step, i, all) => {
            const last = i === all.length - 1;
            const between = i > 0 && !last && (phone ? i !== all.length - 2 : i < all.length - 3);
            if (between) return i === 1 ? <span key="gap" className="mut">› …</span> : null;
            return (
              <span key={step.path} className="row step">
                {i > 0 && <span className="mut">›</span>}
                <button className="btn ghost" aria-current={last ? "location" : undefined} title={step.path} onClick={() => open(step.path)}>
                  <span className="ell">{step.path === space.home ? "Home" : step.name}</span>
                </button>
              </span>
            );
          })}
        </nav>
        <div className="row wrap spstatus">
          {space.scan ? (
            <Progress scan={space.scan} home={space.home} cancel={() => void ask({ do: "cancel_scan" })} />
          ) : current && folder ? (
            <>
              <span className="mut grow s2">
                Measured <Ago at={folder.scan.at} /> · {(folder.files + folder.folders).toLocaleString()} items ·{" "}
                <b className="fg2">{bytes(folder.bytes)}</b> in this folder
              </span>
              <button className="btn pri" title={`Measures ${folder.scan.root} again`} onClick={() => scan(folder.scan.root)}>
                <Icon name="refresh" />
                Rescan
              </button>
            </>
          ) : null}
        </div>
        {space.scan_error && (
          <p className="note err spnote" role="alert">
            <Icon name="warn" />
            {space.scan_error}
          </p>
        )}
        {current && folder && <Denied folder={folder} />}
        {folder ? (
          current || !known ? (
            <Contents
              key={folder.path}
              folder={folder}
              dim={!!space.scan}
              selected={place.selected}
              select={(name) => setPlace({ folder: place.folder, selected: name ? [name] : [] })}
              open={(name) => open(join(folder.path, name))}
              up={() => folder.path !== root && open(trail(root, folder.path).at(-2)?.path ?? root)}
              browse={show && (() => show("browse"))}
              remove={setRemoving}
            />
          ) : (
            <Skeleton />
          )
        ) : !current ? (
          <Skeleton />
        ) : space.scan ? (
          <div className="empty">The sizes appear here when the scan is finished. You can use other screens meanwhile.</div>
        ) : (
          <div className="empty spfirst">
            <p>{root === path ? "The sizes in here were never measured." : "This folder is not in any scan yet."}</p>
            <button className="btn pri" onClick={() => scan(path)}>
              <Icon name="act" />
              {path === space.home ? "Scan the home folder" : `Scan ${path}`}
            </button>
            <p className="hint">Only reads names and sizes. Runs in the background and gives way to other programs.</p>
          </div>
        )}
        {pc && <Work pc={pc.id} jobs={jobs} />}
      </div>
      {removing && pc && folder && (
        <DeleteDialog
          pc={pc.id}
          pcName={pc.name}
          folder={folder.path}
          chosen={[{ name: removing.name, kind: removing.kind === "file" ? "file" : "folder", size: removing.bytes, modified: 0, writable: true }]}
          trash={trash.some((t) => inside(t, folder.path))}
          start={(permanent) => {
            setPlace({ folder: place.folder, selected: [] });
            askFiles(pc.id, { do: "delete", paths: [join(folder.path, removing.name)], permanent }, "id").catch((e: unknown) => toast(sentence(e), "err"));
          }}
          onClose={() => setRemoving(null)}
        />
      )}
      {picking && (
        <Dialog label="Drives and places" onClose={() => setPicking(false)}>
          <DialogHead title="Drives and places" onClose={() => setPicking(false)} />
          <div className="spplaces">{places}</div>
        </Dialog>
      )}
    </div>
  );
}

const NO_JOBS: never[] = [];

const Skeleton = () => (
  <div aria-hidden="true">
    {Array.from({ length: 6 }, (_, i) => (
      <div key={i} className="skel" />
    ))}
  </div>
);

function Ago({ at }: { at: number }) {
  const [, tick] = useState(0);
  useEffect(() => {
    const timer = setInterval(() => tick((n) => n + 1), 30_000);
    return () => clearInterval(timer);
  }, []);
  const age = Date.now() - at;
  return <span title={new Date(at).toLocaleString()}>{age < 60_000 ? "just now" : `${duration(age)} ago`}</span>;
}

function Places({ drives, space, path, open }: { drives: Drive[]; space: State; path: string; open(path: string): void }) {
  const roots = space.scans.map((s) => s.root).filter((r) => r !== space.home && !drives.some((d) => d.mount === r));
  return (
    <>
      <h3>Drives</h3>
      {drives.map((d) => {
        const share = ((d.total - d.available) / d.total) * 100;
        const colour = { "": "blue", warn: "amber", crit: "red" }[level(share)];
        return (
          <button key={d.mount} className={`drv ${d.mount === path ? "sel" : ""}`} aria-pressed={d.mount === path} onClick={() => open(d.mount)}>
            <span className="row">
              <Icon name="disk" className="mut" />
              <b className="ell grow">{d.mount}</b>
              <span className={`num c-${colour === "blue" ? "green" : colour}`}>
                {Math.round(share)}%{colour === "red" && " !"}
              </span>
            </span>
            <span className="bar">
              <i style={{ width: `${share}%`, background: `var(--${colour})` }} />
            </span>
            <small>
              {bytes(d.available)} of {bytes(d.total)} free
            </small>
            <small className="ell">{d.device}</small>
          </button>
        );
      })}
      <h3>Places</h3>
      {[space.home, ...roots].map((p) => (
        <button key={p} className={`li ${p === path ? "sel" : ""}`} aria-pressed={p === path} title={p} onClick={() => open(p)}>
          <Icon name="folder" className="mut" />
          <span className="ell">{p === space.home ? "Home" : p}</span>
        </button>
      ))}
    </>
  );
}

function Progress({ scan, home, cancel }: { scan: Scan; home: string; cancel(): void }) {
  // A drive holds things that cannot be counted, so the estimate is never quite right.
  const share = scan.expected ? Math.min(0.99, scan.bytes / scan.expected) : null;
  const name = scan.root === home ? "the home folder" : scan.root;
  return (
    <>
      <span className="row grow wrap">
        <StateMark state="running" label={false} />
        <span role="status" className="sr">{`Scanning ${name}`}</span>
        <span className="num" aria-hidden="true">
          Scanning {name}… {share !== null && `${Math.floor(share * 100)}% · `}
          {(scan.files + scan.folders).toLocaleString()} items · {bytes(scan.bytes)}
        </span>
        {share !== null && (
          <span className="prog" role="progressbar" aria-label="Scan" aria-valuenow={Math.floor(share * 100)} aria-valuemin={0} aria-valuemax={100}>
            <i style={{ transform: `scaleX(${share})` }} />
          </span>
        )}
      </span>
      <button className="btn" onClick={cancel}>
        Cancel
      </button>
    </>
  );
}

function Denied({ folder }: { folder: Folder }) {
  // Only the first names of a scan are known, so below its root the number is a minimum.
  const names = folder.denied.filter((d) => inside(folder.path, d));
  const all = folder.path === folder.scan.root;
  const denied = all ? folder.scan.denied : names.length;
  if (!denied) return null;
  const more = folder.scan.denied > folder.denied.length;
  return (
    <details className="more spnote">
      <summary>
        <span>
          {!all && more && "At least "}
          {denied === 1 ? "1 folder" : `${denied.toLocaleString()} folders`} could not be read, so the real size is larger
        </span>
      </summary>
      <div className="spdenied mono">
        {names.map((d) => (
          <span key={d}>{d}</span>
        ))}
        {all && more && <span className="mut">and {(denied - names.length).toLocaleString()} more</span>}
      </div>
    </details>
  );
}

// ------------------------------------------------------------ one folder

const share = (part: number, folder: Folder) => `${((part / (folder.bytes || 1)) * 100).toFixed(1)}%`;
/** Another drive is not deleted from here, and a name that is not text only Browse knows exactly. */
const canGo = (e: Entry) => e.kind !== "drive" && !e.name.includes("\ufffd");
const isOpen = (e: Entry) => e.kind === "folder";
const KINDS = { folder: "folder", file: "file", drive: "another drive", denied: "folder without permission" };

function Contents(p: {
  folder: Folder;
  dim: boolean;
  selected: string[];
  select(name: string | null): void;
  open(name: string): void;
  up(): void;
  browse?: () => void;
  remove(e: Entry): void;
}) {
  const { folder } = p;
  // Browse may hold several; this screen shows one at a time.
  const chosen = folder.entries.find((e) => p.selected.includes(e.name)) ?? null;
  const body = useRef<HTMLDivElement>(null);
  const press = (e: Entry) => (chosen === e && isOpen(e) ? p.open(e.name) : p.select(e.name));
  const keys = (e: React.KeyboardEvent) => {
    const by = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[e.key];
    if (e.key === "Backspace") p.up();
    else if (e.key === "Escape" && chosen) p.select(null);
    else if (e.key === "Delete" && chosen && canGo(chosen)) p.remove(chosen);
    else if (by || e.key === "Home" || e.key === "End") {
      const all = [...e.currentTarget.querySelectorAll<HTMLElement>("[data-entry]")];
      const at = all.indexOf(document.activeElement as HTMLElement);
      const to = e.key === "Home" ? 0 : e.key === "End" ? all.length - 1 : Math.max(0, Math.min(all.length - 1, at + (by ?? 0)));
      if (by && to === at) return;
      all[to]?.focus();
    } else return;
    e.preventDefault();
  };
  // A key press that opened this folder leaves the focus nowhere.
  useEffect(() => {
    if (document.activeElement === document.body) body.current?.querySelector<HTMLElement>(".tml [data-entry]")?.focus({ preventScroll: true, focusVisible: false } as FocusOptions);
  }, []);
  const stop = chosen ?? folder.entries[0];
  return (
    <>
      <div className="fbody" ref={body}>
        <div className="tmw">
          <Treemap folder={folder} chosen={chosen} stop={stop} dim={p.dim} press={press} keys={keys} />
          <span className="hint only-d">
            Box area is size on the drive. Tinted: folder. Plain: file. Hatched: small items together. Click selects, a second click goes deeper,
            Backspace goes back, Del deletes.
          </span>
        </div>
        <div className="tml">
          <div className="list" role="group" aria-label="Largest first" onKeyDown={keys}>
            {folder.entries.map((e) => (
              <Row key={e.name} e={e} folder={folder} selected={chosen === e} stop={stop === e} press={() => press(e)} />
            ))}
            <Others text="smaller folders" rest={folder.other_folders} folder={folder} />
            <Others text="other files" rest={folder.other_files} folder={folder} />
            {!folder.entries.length && !folder.other_files.count && <div className="empty">This folder is empty.</div>}
          </div>
        </div>
      </div>
      {chosen && (
        <div className="selbar" role="toolbar" aria-label="Actions for the selection">
          <b className="ell">{chosen.name}</b>
          <span className="fg2 num">{chosen.kind === "drive" ? "not counted" : bytes(chosen.bytes)}</span>
          <span className="grow" />
          {isOpen(chosen) && (
            <button className="btn" onClick={() => p.open(chosen.name)}>
              <Icon name="folder" />
              Go deeper
            </button>
          )}
          {p.browse && (
            <button className="btn" aria-label="Show in Browse" onClick={p.browse}>
              <Icon name="file" />
              <span className="lb">Show in Browse</span>
            </button>
          )}
          {canGo(chosen) && (
            <button className="btn dan" aria-label="Delete…" title="Delete… (Del)" onClick={() => p.remove(chosen)}>
              <Icon name="trash" />
              <span className="lb">Delete…</span>
            </button>
          )}
          <button className="btn ghost icon" aria-label="Clear the selection" onClick={() => p.select(null)}>
            <Icon name="x" />
          </button>
        </div>
      )}
    </>
  );
}

function Row({ e, folder, selected, stop, press }: { e: Entry; folder: Folder; selected: boolean; stop: boolean; press(): void }) {
  const note = { drive: "Another drive, not counted here", denied: "No permission to look inside", folder: "", file: "" }[e.kind];
  return (
    <button className={`li ${selected ? "sel" : ""}`} aria-pressed={selected} data-entry tabIndex={stop ? 0 : -1} title={e.name} onClick={press}>
      <Icon name={e.kind === "file" ? "file" : e.kind === "drive" ? "disk" : e.kind === "denied" ? "lock" : "folder"} className={isOpen(e) ? "c-blue" : "mut"} />
      <span className="two">
        <span className="ell">{e.name}</span>
        {note ? (
          <small className="ell">{note}</small>
        ) : (
          <span className="bar thin">
            <i style={{ width: share(e.bytes, folder) }} />
          </span>
        )}
      </span>
      {e.kind !== "drive" && (
        <>
          <span className="num fg2 spsize">{bytes(e.bytes)}</span>
          <span className="num mut spshare">{share(e.bytes, folder)}</span>
        </>
      )}
      {isOpen(e) ? <Icon name="chevr" className="mut" /> : <span className="spgap" />}
    </button>
  );
}

function Others({ text, rest, folder }: { text: string; rest: { count: number; bytes: number }; folder: Folder }) {
  if (!rest.count) return null;
  return (
    <div className="li">
      <span className="spgap" />
      <span className="two mut">
        {rest.count.toLocaleString()} {text}
      </span>
      <span className="num fg2 spsize">{bytes(rest.bytes)}</span>
      <span className="num mut spshare">{share(rest.bytes, folder)}</span>
      <span className="spgap" />
    </div>
  );
}

function useSize() {
  const [size, setSize] = useState({ w: 0, h: 0 });
  const watch = useCallback((el: HTMLElement | null) => {
    if (!el) return;
    const seen = new ResizeObserver(() => setSize({ w: el.clientWidth, h: el.clientHeight }));
    seen.observe(el);
    return () => seen.disconnect();
  }, []);
  return [size, watch] as const;
}

const at = (b: Box<unknown>) => ({ left: b.x, top: b.y, width: b.w, height: b.h });

function Treemap(p: { folder: Folder; chosen: Entry | null; stop?: Entry; dim: boolean; press(e: Entry): void; keys(e: React.KeyboardEvent): void }) {
  const [{ w, h }, ref] = useSize();
  const boxes = squarify(tiles(p.folder), (t) => t.area, w, h);
  const shown = boxes.some((b) => b.item.entry === p.stop);
  return (
    <div className={`tm ${p.dim ? "scan" : ""}`} ref={ref} role="group" aria-label="Map of this folder. The list holds the same items." onKeyDown={p.keys}>
      {boxes.map((b, i) => (
        <MapBox key={b.item.entry?.name ?? "/"} box={b} folder={p.folder} chosen={p.chosen} stop={shown ? b.item.entry === p.stop : i === 0} press={p.press} />
      ))}
    </div>
  );
}

function MapBox({ box, folder, chosen, stop, press }: { box: Box<Tile>; folder: Folder; chosen: Entry | null; stop: boolean; press(e: Entry): void }) {
  const { entry: e, bytes: size, text } = box.item;
  const roomy = box.w > 64 && box.h > 44;
  const label = `${text}, ${e ? `${KINDS[e.kind]}, ` : ""}${bytes(size)}, ${share(size, folder)} of this folder`;
  const inner = (
    <>
      {box.w > 40 && box.h > 22 && <span className="ell name">{text}</span>}
      {roomy && (
        <small className="ell">
          {bytes(size)} · {share(size, folder)}
        </small>
      )}
    </>
  );
  if (!e)
    return (
      <div className="tmb x" style={at(box)} title={label}>
        {inner}
      </div>
    );
  return (
    <button
      className={`tmb ${isOpen(e) ? "" : "f"} ${chosen === e ? "sel" : ""}`}
      style={at(box)}
      title={label}
      aria-label={label}
      aria-pressed={chosen === e}
      data-entry
      tabIndex={stop ? 0 : -1}
      onClick={() => press(e)}
    >
      {inner}
      {box.w > 110 && box.h > 90 && e.inside.length > 0 && (
        <span className="in">
          {squarify(e.inside, (n) => n, box.w - 8, box.h - 49).map((i, n) => (
            <i key={n} style={at(i)} />
          ))}
        </span>
      )}
    </button>
  );
}
