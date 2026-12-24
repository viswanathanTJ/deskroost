import { type ReactNode, useEffect, useMemo, useState } from "react";
import { nice, paths, type Point } from "../chart";
import type { Chat, Process, Sample } from "../proto";
import { drivePercent, memPercent, memUsed } from "../shell";
import { hub, showPane, useApp, useCurrentPc, usePcData } from "../state";
import { bytes, chatName, Icon, mbits, percent, Segments } from "../ui";
import { askToEnd, Ending } from "./ending";
import { chatApp, chatFinder } from "./programs";

const RANGES = { live: 5 * 60_000, h1: 3_600_000, d1: 86_400_000, d7: 7 * 86_400_000, d30: 30 * 86_400_000 };
type Range = keyof typeof RANGES;

interface Series {
  name: string;
  of(s: Sample): number | null;
}
interface Graph {
  title: string;
  /** Fixed top of the scale, else a round number above the highest value. */
  max?: number;
  format(v: number): string;
  series: Series[];
}
interface Item {
  id: string;
  name: string;
  note?: string;
  icon: string;
  colour?: string;
  now?: string;
  graphs?: Graph[];
  properties?: [string, ReactNode][];
}
/** Drives such as /boot say nothing about the space a person has. */
const SMALL = 5e9;
const NONE = <span className="mut">not available</span>;
const pct = (v: number) => `${Math.round(v)}%`;
const degrees = (v: number) => `${Math.round(v)} °C`;
const speed = (v: number) => `${bytes(v)}/s`;
const net = (v: number) => `${mbits(v)} Mbit/s`;
const KIND = { wifi: "Wi-Fi", ethernet: "Ethernet", tailscale: "Tailscale", other: "Network" };

/** What this PC has. A part it does not have gets no entry. */
function itemsOf(s: Sample, chats: Chat[]): Item[] {
  const items: Item[] = [
    { id: "apps", name: "Apps", icon: "app" },
    { id: "processes", name: "Processes", icon: "cog" },
    {
      id: "cpu",
      name: "Processor",
      icon: "cpu",
      colour: "blue",
      now: percent(s.cpu_percent),
      graphs: [{ title: "Use of all threads together", max: 100, format: pct, series: [{ name: "Processor", of: (x) => x.cpu_percent }] }],
      properties: [
        ["Threads", s.cores_percent.length],
        ["Load, last minute", s.load1?.toFixed(2) ?? NONE],
        ["Temperature", s.cpu_temp_c == null ? NONE : `${Math.round(s.cpu_temp_c)} °C`],
      ],
    },
    {
      id: "memory",
      name: "Memory",
      icon: "ram",
      colour: "purple",
      now: percent(memPercent(s)),
      graphs: [
        { title: "RAM", max: s.mem_total, format: bytes, series: [{ name: "Used", of: memUsed }] },
        ...(s.swap_total ? [{ title: "Swap", max: s.swap_total, format: bytes, series: [{ name: "Used", of: (x: Sample) => x.swap_used }] }] : []),
      ],
      properties: [
        ["Installed", bytes(s.mem_total)],
        ["Available", bytes(s.mem_available)],
        ["Claude chats, about", bytes(chats.reduce((n, c) => n + c.rss_bytes, 0))],
        ["Swap", s.swap_total ? `${bytes(s.swap_used)} of ${bytes(s.swap_total)}` : "none"],
      ],
    },
  ];
  if (s.gpu_percent != null) {
    items.push({
      id: "gpu",
      name: "GPU",
      icon: "gauge",
      colour: "red",
      now: percent(s.gpu_percent),
      graphs: [{ title: "Use", max: 100, format: pct, series: [{ name: "GPU", of: (x) => x.gpu_percent }] }],
    });
  }
  if (s.temps.length) {
    const hottest = s.temps.reduce((a, b) => (b.value > a.value ? b : a));
    items.push({
      id: "temps",
      name: "Temperatures",
      icon: "temp",
      colour: "red",
      now: degrees(hottest.value),
      graphs: s.temps.map((t) => ({
        title: t.name,
        max: 100,
        format: degrees,
        series: [{ name: "Now", of: (x: Sample) => x.temps.find((y) => y.name === t.name)?.value ?? null }],
      })),
      properties: [
        ["Hottest", `${hottest.name}, ${degrees(hottest.value)}`],
        ...s.fans.map((f): [string, ReactNode] => [f.name, f.value ? `${Math.round(f.value)} turns a minute` : "stands still"]),
      ],
    });
  }
  for (const d of s.drives.filter((x) => x.total >= SMALL)) {
    const at = (x: Sample) => x.drives.find((y) => y.mount === d.mount);
    items.push({
      id: `drive ${d.mount}`,
      name: "Drive",
      note: d.mount,
      icon: "disk",
      colour: "amber",
      now: percent(drivePercent(d)),
      graphs: [
        {
          title: "Activity",
          format: speed,
          series: [
            { name: "Reading", of: (x) => at(x)?.read_bps ?? null },
            { name: "Writing", of: (x) => at(x)?.write_bps ?? null },
          ],
        },
        { title: "Space used", max: d.total, format: bytes, series: [{ name: "Used", of: (x) => { const y = at(x); return y ? y.total - y.available : null; } }] },
      ],
      properties: [
        ["Mounted at", <span className="mono">{d.mount}</span>],
        ["Device", <span className="mono">{d.device}</span>],
        ["File system", d.fs],
        ["Size", bytes(d.total)],
        ["Free", bytes(d.available)],
      ],
    });
  }
  for (const n of s.nets.filter((x) => x.up)) {
    const at = (x: Sample) => x.nets.find((y) => y.name === n.name);
    items.push({
      id: `net ${n.name}`,
      name: KIND[n.kind],
      note: n.name,
      icon: n.kind === "wifi" ? "wifi" : "eth",
      colour: "cyan",
      now: n.rx_bps == null ? "–" : `↓ ${mbits(n.rx_bps)}`,
      graphs: [
        {
          title: "Traffic",
          format: net,
          series: [
            { name: "Receiving", of: (x) => at(x)?.rx_bps ?? null },
            { name: "Sending", of: (x) => at(x)?.tx_bps ?? null },
          ],
        },
      ],
      properties: [
        ["Interface", <span className="mono">{n.name}</span>],
        ["Received since start", bytes(n.rx_total)],
        ["Sent since start", bytes(n.tx_total)],
      ],
    });
  }
  return items;
}

export function Resources() {
  const pc = useCurrentPc();
  const phone = useApp((s) => s.phone);
  const { sample, recent, chats } = usePcData();
  const [chosen, setChosen] = useState<string | null>(null);
  if (!pc?.online || !sample) {
    return <div className="empty">{pc && !pc.online ? `${pc.name} is offline. Its readings come back when it reconnects.` : "Waiting for the first reading…"}</div>;
  }
  const items = itemsOf(sample, chats ?? []);
  const item = items.find((i) => i.id === chosen) ?? (phone ? null : items[0]);
  return (
    <div className="scr rs">
      {(!phone || !item) && (
        <nav className="rsl" aria-label="Parts of this PC">
          {items.map((i) => (
            <button key={i.id} className={`rsi ${i.graphs ? "hw" : ""}`} aria-current={i.id === item?.id} onClick={() => setChosen(i.id)}>
              <span className="rsh">
                <Icon name={i.icon} />
                <span className="grow ell">
                  {i.name} {i.note && <small>{i.note}</small>}
                </span>
                <span className="num">{i.now}</span>
              </span>
              {i.graphs && <Mini samples={recent} graph={i.graphs[0]} colour={i.colour} />}
            </button>
          ))}
        </nav>
      )}
      {item && (
        <section className="rsp" key={`${pc.id} ${item.id}`} aria-label={item.name}>
          {item.graphs ? (
            <Hardware pc={pc.id} item={item} back={phone ? () => setChosen(null) : undefined} sample={sample} />
          ) : (
            <Programs pc={pc.id} item={item} back={phone ? () => setChosen(null) : undefined} />
          )}
        </section>
      )}
      <Ending />
    </div>
  );
}

function Head({ item, back, children }: { item: Item; back?: () => void; children: ReactNode }) {
  return (
    <div className="shead">
      {back && (
        <button className="btn ghost icon" aria-label="Back to the list" onClick={back}>
          <Icon name="back" />
        </button>
      )}
      <h1 className="ell">
        {item.name} {item.note && <small className="mut">{item.note}</small>}
      </h1>
      <span className="grow" />
      {children}
    </div>
  );
}

const points = (samples: Sample[], s: Series): Point[] => samples.map((x) => ({ at: x.at, v: s.of(x) }));
const topOf = (samples: Sample[], g: Graph) =>
  g.max ?? nice(Math.max(1024, ...samples.flatMap((x) => g.series.map((s) => s.of(x) ?? 0))));

function Mini({ samples, graph, colour }: { samples: Sample[]; graph?: Graph; colour?: string }) {
  const last = samples.at(-1);
  const series = graph?.series[0];
  if (!graph || !series || !last) return <span className="rsm" />;
  const p = paths(points(samples, series), last.at - RANGES.live, last.at, topOf(samples, graph));
  return (
    <span className="rsm" style={{ color: `var(--${colour})` }}>
      <svg className="mini" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
        <path className="a" d={p.area} />
        <path className="l" d={p.line} />
      </svg>
    </span>
  );
}

/** Stored samples of a range. Live adds what arrives while the page is open. */
function useSamples(pc: string, range: Range): { samples: Sample[]; failed: boolean } {
  const { recent } = usePcData();
  const [stored, setStored] = useState<{ range: Range; samples: Sample[] } | null>(null);
  const [failed, setFailed] = useState(false);
  const link = useApp((s) => s.link);
  useEffect(() => {
    let on = true;
    const load = () => {
      const now = Date.now();
      hub.request(pc, { op: "history", from: now - RANGES[range], to: now }).then(
        (h) => {
          if (!on) return;
          setStored({ range, samples: h.samples });
          setFailed(false);
        },
        () => on && setFailed(true),
      );
    };
    if (link === "online") load();
    const timer = range === "live" ? 0 : setInterval(load, 60_000);
    return () => {
      on = false;
      clearInterval(timer);
    };
  }, [pc, range, link]);
  const samples = useMemo(() => {
    const kept = stored?.range === range ? stored.samples : [];
    if (range !== "live") return kept;
    const last = kept.at(-1)?.at ?? 0;
    const from = Date.now() - RANGES.live;
    return [...kept, ...recent.filter((s) => s.at > last)].filter((s) => s.at >= from);
  }, [stored, range, recent]);
  return { samples, failed: failed && !samples.length };
}

const clock = (at: number, range: Range) =>
  new Date(at).toLocaleString(
    [],
    range === "d7" || range === "d30"
      ? { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" }
      : { hour: "2-digit", minute: "2-digit", ...(range === "live" && { second: "2-digit" }) },
  );

function Hardware({ pc, item, back, sample }: { pc: string; item: Item; back?: () => void; sample: Sample }) {
  const [range, setRange] = useState<Range>("live");
  const [hover, setHover] = useState<number | null>(null);
  const [pick, setPick] = useState<number | null>(null);
  const { samples, failed } = useSamples(pc, range);
  const to = samples.at(-1)?.at ?? Date.now();
  const from = to - RANGES[range];
  const near = (at: number) =>
    samples.reduce<Sample | null>((a, s) => (a && Math.abs(a.at - at) <= Math.abs(s.at - at) ? a : s), null);
  const mark = hover ?? pick;
  const shown = mark == null ? samples.at(-1) : near(mark);
  const step = (by: number) => {
    const at = samples.findIndex((s) => s === shown);
    setHover(samples[Math.max(0, Math.min(samples.length - 1, at + by))]?.at ?? null);
  };
  return (
    <>
      <Head item={item} back={back}>
        <Segments<Range>
          label="Time range"
          value={range}
          options={[
            ["live", "Live"],
            ["h1", "1 h"],
            ["d1", "24 h"],
            ["d7", "7 d"],
            ["d30", "30 d"],
          ]}
          onChange={(r) => {
            setRange(r);
            setPick(null);
            setHover(null);
          }}
        />
      </Head>
      <div className="rsbody">
        <div className="rsmax">
          <h2>{item.id === "temps" ? "Over time" : "Usage"}</h2>
          <div
            className="panel hist"
            tabIndex={0}
            role="group"
            aria-label="Graphs. Left and right move the time, Enter shows what was using it then."
            onKeyDown={(e) => {
              if (e.key === "ArrowLeft") step(-1);
              else if (e.key === "ArrowRight") step(1);
              else if (e.key === "Enter" && hover) setPick(hover);
              else if (e.key === "Escape") {
                setHover(null);
                setPick(null);
              } else return;
              e.preventDefault();
            }}
          >
            {item.graphs?.map((g) => {
              const max = topOf(samples, g);
              const at = (e: React.MouseEvent<HTMLElement>) => {
                const r = e.currentTarget.getBoundingClientRect();
                return near(from + ((e.clientX - r.left) / r.width) * (to - from))?.at ?? null;
              };
              return (
                <section className="ch" key={g.title} aria-label={g.title}>
                  <div className="plot" onMouseMove={(e) => setHover(at(e))} onMouseLeave={() => setHover(null)} onClick={(e) => setPick(at(e))}>
                    <div className="yl" aria-hidden="true">
                      <span>{g.format(max).replace(/ (Mbit\/s|°C)$/, "")}</span>
                      <span>0</span>
                    </div>
                    <svg className="pl" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
                      <path className="g" d="M0 25H100M0 50H100M0 75H100" />
                      {g.series.map((s, i) => {
                        const p = paths(points(samples, s), from, to, max);
                        const colour = `var(--${item.colour})`;
                        return i ? (
                          <path key={s.name} className="l2" d={p.line} />
                        ) : (
                          <g key={s.name}>
                            <path className="a" fill={colour} d={p.area} />
                            <path className="l" stroke={colour} d={p.line} />
                          </g>
                        );
                      })}
                    </svg>
                    {mark != null && shown && (
                      <i className={hover == null ? "pk" : "xh"} style={{ display: "block", left: `${((shown.at - from) / (to - from)) * 100}%` }} />
                    )}
                  </div>
                  <div className="xl" aria-hidden="true">
                    <span>{clock(from, range)}</span>
                    <span>{clock(to, range)}</span>
                  </div>
                  <div className="cv">
                    <span className="fg2">{g.title}</span>
                    {g.series.map((s, i) => {
                      const v = shown ? s.of(shown) : null;
                      return (
                        <span className="lg" key={s.name}>
                          <svg viewBox="0 0 18 6" aria-hidden="true">
                            <path d="M0 3H18" stroke={i ? "var(--fg2)" : `var(--${item.colour})`} strokeWidth="2" strokeDasharray={i ? "4 3" : undefined} />
                          </svg>
                          {s.name} <b className="num">{v == null ? "–" : g.format(v)}</b>
                        </span>
                      );
                    })}
                  </div>
                </section>
              );
            })}
          </div>
          <p className="hint">
            {failed
              ? "The stored readings could not be loaded."
              : mark != null && shown
                ? clock(shown.at, range)
                : "Click a moment to see what was using it then."}
          </p>
          {pick != null && <Then pc={pc} at={pick} by={item.id === "memory" ? "rss_bytes" : "cpu_percent"} label={clock(pick, range)} onClose={() => setPick(null)} />}
          {item.id === "cpu" && (
            <>
              <h2>Each thread now</h2>
              <div className="panel">
                <div className="coreg">
                  {sample.cores_percent.map((v, i) => (
                    <span className="core" key={i}>
                      <span className="fg2">{i + 1}</span>
                      <span className="bar">
                        <i style={{ width: `${v}%` }} />
                      </span>
                      <b className="num">{pct(v)}</b>
                    </span>
                  ))}
                </div>
              </div>
            </>
          )}
          {item.properties && (
            <>
              <h2>Properties</h2>
              <div className="props">
                {item.properties.map(([name, value]) => (
                  <div key={name}>
                    <span className="fg2">{name}</span>
                    <span>{value}</span>
                  </div>
                ))}
              </div>
            </>
          )}
        </div>
      </div>
    </>
  );
}

function Then(p: { pc: string; at: number; by: "rss_bytes" | "cpu_percent"; label: string; onClose(): void }) {
  const { pc, at, by } = p;
  const [found, setFound] = useState<{ at: number | null; processes: Process[] } | "failed" | null>(null);
  useEffect(() => {
    let on = true;
    setFound(null);
    hub.request(pc, { op: "processes_at", at }).then(
      (r) => on && setFound(r),
      () => on && setFound("failed"),
    );
    return () => {
      on = false;
    };
  }, [pc, at]);
  // Stored once a minute, so anything further away is another moment.
  const usable = found && found !== "failed" && found.at != null && Math.abs(found.at - at) < 10 * 60_000 ? found.processes : null;
  return (
    <div className="panel">
      <div className="row wrap">
        <h3>What was using it at {p.label}</h3>
        <span className="grow" />
        <button className="btn sm" onClick={p.onClose}>
          <Icon name="x" />
          Back to now
        </button>
      </div>
      {!found ? (
        <p className="mut">Loading…</p>
      ) : !usable ? (
        <p className="fg2">{found === "failed" ? "This could not be loaded." : "No programs were recorded around that time."}</p>
      ) : (
        <div className="props flat">
          {[...usable]
            .sort((a, b) => b[by] - a[by])
            .slice(0, 6)
            .map((x) => (
              <div key={`${x.pid} ${x.start_ticks}`}>
                <span className="ell">{x.name}</span>
                <span className="num">
                  {pct(x.cpu_percent)} <span className="mut">{bytes(x.rss_bytes)}</span>
                </span>
              </div>
            ))}
        </div>
      )}
    </div>
  );
}

// ------------------------------------------------------------ apps and processes

interface Row {
  id: string;
  name: string;
  note: string;
  pane?: string | null;
  chat?: boolean;
  /** Only for a single process. */
  process?: Process;
  cpu: number;
  memory: number;
  read: number | null;
  write: number | null;
}
type Column = "name" | "cpu" | "memory" | "read" | "write";
const add = (a: number | null, b: number | null) => (a == null ? b : b == null ? a : a + b);

export function appRows(all: Process[], chats: Chat[]): Row[] {
  const chatOf = chatFinder(all, chats);
  const rows = new Map<string, Row & { n: number }>();
  for (const p of all) {
    const chat = chatOf(p);
    const id = chat ? chatApp(chat.pid) : p.app;
    const r = rows.get(id) ?? { id, name: chat ? `Claude chat: ${chatName(chat)}` : p.app, note: "", chat: !!chat, pane: chat?.pane, cpu: 0, memory: 0, read: null, write: null, n: 0 };
    r.n++;
    r.cpu += p.cpu_percent;
    r.memory += p.rss_bytes;
    r.read = add(r.read, p.read_bps);
    r.write = add(r.write, p.write_bps);
    r.note = `${chat ? `${chat.profile} · ` : ""}${r.n} ${r.n === 1 ? "process" : "processes"}`;
    rows.set(id, r);
  }
  return [...rows.values()];
}

function Programs({ pc, item, back }: { pc: string; item: Item; back?: () => void }) {
  const { chats, sample } = usePcData();
  const [all, setAll] = useState<Process[] | null>(null);
  const [failed, setFailed] = useState(false);
  const [query, setQuery] = useState("");
  const [picked, setPicked] = useState<string | null>(null);
  const [sort, setSort] = useState<{ by: Column; up: boolean }>({ by: "memory", up: false });
  useEffect(() => {
    let on = true;
    let timer = 0;
    const load = async () => {
      try {
        const got = await hub.request(pc, { op: "processes" });
        if (on) {
          setAll(got);
          setFailed(false);
        }
      } catch {
        if (on) setFailed(true);
      }
      if (on) timer = window.setTimeout(() => void load(), 3000);
    };
    void load();
    return () => {
      on = false;
      clearTimeout(timer);
    };
  }, [pc]);
  const threads = sample?.cores_percent.length || 1;
  const rows = useMemo(() => {
    if (!all) return [];
    const list: Row[] =
      item.id === "apps"
        ? appRows(all, chats ?? [])
        : all.map((p) => ({ id: `${p.pid} ${p.start_ticks}`, name: p.name, note: `${p.pid} · ${p.user}`, cpu: p.cpu_percent, memory: p.rss_bytes, read: p.read_bps, write: p.write_bps, process: p }));
    const q = query.toLowerCase();
    const way = sort.up ? 1 : -1;
    return list
      .filter((r) => `${r.name} ${r.note}`.toLowerCase().includes(q))
      // Chats stay on top, whatever the order.
      .sort((a, b) => Number(!!b.chat) - Number(!!a.chat) || way * (sort.by === "name" ? a.name.localeCompare(b.name) : (a[sort.by] ?? -1) - (b[sort.by] ?? -1)));
  }, [all, chats, item.id, query, sort]);
  const pick = rows.find((r) => r.id === picked);
  const column = (by: Column, label: string, extra = "") => (
    <button
      className={`${by === "name" ? "" : "r"} ${sort.by === by ? "on" : ""} ${extra}`}
      onClick={() => setSort({ by, up: sort.by === by ? !sort.up : by === "name" })}
    >
      {label}
      {sort.by === by && (sort.up ? " ↑" : " ↓")}
    </button>
  );
  const disk = (v: number | null) => (v == null ? "–" : v < 1024 ? "0" : speed(v));
  const end = (r: Row) =>
    askToEnd(
      r.process
        ? { kind: "process", pid: r.process.pid, start_ticks: r.process.start_ticks, name: r.name }
        : { kind: "app", app: r.id, name: r.name },
    );
  // Hundreds of rows redrawn every few seconds would be felt while typing.
  const LIMIT = 200;
  return (
    <>
      <Head item={item} back={back}>
        <label className="field procq">
          <Icon name="search" />
          <span className="sr">Search</span>
          <input placeholder={`Search ${item.name.toLowerCase()}`} value={query} onChange={(e) => setQuery(e.target.value)} autoComplete="off" />
        </label>
      </Head>
      <div className="atbl">
        <div className="ahead">
          {column("name", "Name")}
          {column("cpu", "Processor")}
          {column("memory", "Memory")}
          {column("read", "Reading", "hp")}
          {column("write", "Writing", "hp")}
        </div>
        <div className="alist">
          {rows.slice(0, LIMIT).map((r) => (
            <div
              className="arow"
              key={r.id}
              aria-selected={r.id === picked}
              onClick={() => setPicked(r.id === picked ? null : r.id)}
            >
              <span className="an">
                {item.id === "apps" && (
                  <span className={`aic ${r.chat ? "c-purple" : ""}`}>
                    <Icon name={r.chat ? "chats" : "app"} />
                  </span>
                )}
                <span className="two">
                  <button aria-pressed={r.id === picked}>{r.name}</button>
                  <small className="ell">{r.note}</small>
                </span>
              </span>
              <span className="num">{(r.cpu / threads).toFixed(1)}%</span>
              <span className="num">{bytes(r.memory)}</span>
              <span className="num fg2 hp">{disk(r.read)}</span>
              <span className="num fg2 hp">{disk(r.write)}</span>
            </div>
          ))}
          {rows.length > LIMIT && <p className="empty">{rows.length - LIMIT} more. Search to find them.</p>}
          {!all && <p className="empty">{failed ? "The list could not be loaded. Trying again…" : "Loading…"}</p>}
          {all && !rows.length && <p className="empty">Nothing matches.</p>}
        </div>
        {pick && (
          <div id="abar">
            <div className="selbar" role="toolbar" aria-label={`Actions for ${pick.name}`}>
              <b className="ell">{pick.name}</b>
              <span className="fg2 num">{bytes(pick.memory)}</span>
              <span className="grow" />
              {pick.pane && (
                <button className="btn" aria-label="Open chat" onClick={() => pick.pane && showPane(pick.pane)}>
                  <Icon name="term" />
                  <span className="lb">Open chat</span>
                </button>
              )}
              <button className="btn dan" onClick={() => end(pick)}>
                <Icon name="stop" />
                {pick.process ? "End…" : pick.chat ? "Stop chat…" : "End app…"}
              </button>
              <button className="btn ghost icon" aria-label="Clear the selection" onClick={() => setPicked(null)}>
                <Icon name="x" />
              </button>
            </div>
          </div>
        )}
        <p className="hint foot">Processor is the share of the whole PC. Memory shared between programs is counted more than once.</p>
      </div>
    </>
  );
}
