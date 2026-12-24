import { useEffect, useMemo, useState } from "react";
import { forecast, nice } from "../chart";
import type { Limits, LimitWindow, UsageRow } from "../proto";
import { hub, useApp } from "../state";
import { count, duration, folderName, Icon, level, modelName, Segments, shortPath } from "../ui";

const HOUR = 3_600_000;
const DAY = 24 * HOUR;
/** Long answers are refused by the hub, so a month is asked for in parts. */
const PART = 5 * DAY;
type Row = UsageRow & { pc: string };
const COLOURS = ["purple", "blue", "cyan", "green", "amber", "red"];

function useRows(): { rows: Row[] | null; failed: boolean } {
  // Text, so that it changes only when a PC comes or goes.
  const online = useApp((s) => s.pcs.filter((p) => p.online).map((p) => p.id).join(" "));
  const [rows, setRows] = useState<Row[] | null>(null);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    let on = true;
    const load = async () => {
      const now = Date.now();
      const parts = Array.from({ length: 30 / 5 }, (_, i) => ({ from: now - (i + 1) * PART, to: now - i * PART }));
      const asked = online.split(" ").filter(Boolean).flatMap((pc) => parts.map((p) => ({ pc, ...p })));
      const got = await Promise.allSettled(
        asked.map(async ({ pc, from, to }) => (await hub.request(pc, { op: "usage", from, to })).map((r) => ({ ...r, pc }))),
      );
      if (!on) return;
      setFailed(got.some((g) => g.status === "rejected"));
      // An hour on the border of two parts can be in both.
      const seen = new Map<string, Row>();
      for (const g of got) {
        if (g.status !== "fulfilled") continue;
        for (const r of g.value) seen.set([r.pc, r.hour, r.profile, r.model, r.project, r.chat].join("\n"), r);
      }
      setRows([...seen.values()]);
    };
    void load();
    const timer = setInterval(() => void load(), 60_000);
    return () => {
      on = false;
      clearInterval(timer);
    };
  }, [online]);
  return { rows, failed };
}

export function Usage() {
  const data = useApp((s) => s.data);
  const { rows, failed } = useRows();
  const [view, setView] = useState<"limits" | "tokens">("limits");
  const [chosen, setChosen] = useState<string | null>(null);
  // An account can be used on both PCs; the newer report counts.
  const limits = new Map<string, Limits>();
  for (const d of Object.values(data)) {
    for (const l of d.limits ?? []) if ((limits.get(l.profile)?.updated_at ?? -1) < l.updated_at) limits.set(l.profile, l);
  }
  const accounts = [...new Set([...limits.keys(), ...(rows ?? []).map((r) => r.profile)])].sort();
  const account = accounts.find((a) => a === chosen) ?? [...limits.values()].sort((a, b) => b.updated_at - a.updated_at)[0]?.profile ?? accounts[0];
  const mine = useMemo(() => (rows ?? []).filter((r) => r.profile === account), [rows, account]);
  const known = account ? limits.get(account) : undefined;
  return (
    <div className="scr">
      <div className="shead">
        <h1 className="only-d">Claude usage</h1>
        <Segments<"limits" | "tokens">
          label="View"
          value={view}
          options={[
            ["limits", "Limits"],
            ["tokens", "Tokens"],
          ]}
          onChange={setView}
        />
        {account && accounts.length > 1 && <Segments label="Claude account" value={account} options={accounts.map((a) => [a, a])} onChange={setChosen} />}
      </div>
      <div className="sbody">
        {failed && (
          <div className="sec">
            <p className="note warn">
              <Icon name="warn" />
              Some token counts could not be loaded, so totals may be too low.
            </p>
          </div>
        )}
        {view === "limits" ? (
          <>
            <div className="cols" id="ulims">
              <Limit name="5-hour limit" hours={5} w={known?.five_hour ?? null} updated={known?.updated_at} />
              <Limit name="Weekly limit" hours={168} w={known?.seven_day ?? null} updated={known?.updated_at} />
            </div>
            <Draining rows={mine} loaded={!!rows} />
          </>
        ) : rows ? (
          <Tokens rows={mine} />
        ) : (
          <div className="empty">Loading…</div>
        )}
      </div>
    </div>
  );
}

const moment = (at: number, hours: number) =>
  new Date(at).toLocaleString([], hours > 24 ? { weekday: "short", hour: "2-digit", minute: "2-digit" } : { hour: "2-digit", minute: "2-digit" });
const perHour = (v: number) => (v >= 10 ? Math.round(v) : v.toFixed(2));

function Limit({ name, hours, w, updated }: { name: string; hours: number; w: LimitWindow | null; updated?: number }) {
  const now = Date.now();
  const head = (
    <div className="row">
      <h3>{name}</h3>
      <span className="grow" />
      {updated && <span className={`s2 ${now - updated > HOUR ? "c-amber" : "mut"}`}>updated {duration(now - updated)} ago</span>}
    </div>
  );
  if (!w) {
    return (
      <div className="panel ulim">
        {head}
        <span className="big mut">not available</span>
        <p className="hint">Type <code>/usage</code> in a Claude chat on this PC. DeskRoost then shows what Claude Code finds. API accounts have no such limits.</p>
      </div>
    );
  }
  if (w.resets_at <= now) {
    return (
      <div className="panel ulim">
        {head}
        <span className="big c-green">reset</span>
        <p className="hint">The new value appears with the next reply in a chat on this account.</p>
      </div>
    );
  }
  const used = w.used_percent;
  // The value may be hours old, so it is measured against the time it was read at.
  const read = Math.min(updated ?? now, now);
  const old = now - read > HOUR / 4;
  const f = forecast(used, w.resets_at, hours, read);
  const out = f.out == null ? null : read + f.out * HOUR;
  const l = level(used, 80, 95);
  const passed = (f.passed / hours) * 100;
  const pace = f.sustainable ? f.rate / f.sustainable : 1;
  // The scale leaves room above the limit.
  const y = (v: number) => 100 - (Math.min(v, 120) / 120) * 100;
  const colour = l === "crit" ? "var(--red)" : l === "warn" ? "var(--amber)" : "var(--purple)";
  return (
    <div className="panel ulim">
      {head}
      <div className="ubig">
        <span className={`big ${l === "crit" ? "c-red" : l === "warn" ? "c-amber" : ""}`}>{Math.round(used)}%</span>
        <span className="fg2">used{l && " !"}</span>
        <span className="fg2 ur">
          resets in <b>{duration(w.resets_at - now)}</b> <span className="mut">({moment(w.resets_at, hours)})</span>
        </span>
      </div>
      <div className="bar over" role="img" aria-label={`${Math.round(used)} percent used, ${Math.round(passed)} percent of the time has passed`}>
        <i style={{ width: `${Math.min(100, used)}%`, background: colour }} />
        <span style={{ left: `${passed}%` }} />
      </div>
      <div className="hint">Mark on the bar: {Math.round(passed)}% of the time {old ? "had passed at that reading" : "has passed"}.</div>
      <div className="upace">
        <b className={!f.early && pace >= 1.05 ? "c-amber" : ""}>
          {f.early ? "Too early for a pace" : pace >= 1.05 ? `${pace.toFixed(1)}x the pace that would last` : pace <= 0.95 ? `${pace.toFixed(1)}x the pace that would last: there is room` : "Just the pace that would last"}
        </b>
        <span className="fg2">
          {perHour(f.rate)}% per hour on average, {perHour(f.sustainable)}% per hour would last until the reset
        </span>
      </div>
      <div className="fcw">
        <div className="plot fcp" role="img" aria-label="Average use so far and where it leads by the reset">
          <div className="yl abs" aria-hidden="true">
            <span style={{ top: `${y(100)}%` }}>100%</span>
            <span style={{ top: `${y(50)}%` }}>50%</span>
            <span style={{ top: "100%" }}>0</span>
          </div>
          <svg className="pl" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
            <path className="g" d={`M0 ${y(50)}H100`} />
            <path d={`M0 ${y(100)}H100`} stroke="var(--red)" strokeWidth="1.5" vectorEffect="non-scaling-stroke" />
            {!f.early && <path className="l2" style={{ stroke: "var(--amber)" }} d={`M${passed} ${y(used)}L${f.end > 120 ? passed + ((120 - used) / f.rate / hours) * 100 : 100} ${y(f.end)}`} />}
            <path className="a" fill="var(--purple)" d={`M0 100L${passed} ${y(used)}V100Z`} />
            <path className="l" stroke="var(--purple)" d={`M0 100L${passed} ${y(used)}`} />
          </svg>
          <span className="fcl c-red" style={{ top: `${y(100)}%` }}>
            limit
          </span>
        </div>
        <div className="xl" aria-hidden="true">
          <span>{moment(w.resets_at - hours * HOUR, hours)}</span>
          <span>reset {moment(w.resets_at, hours)}</span>
        </div>
        <div className="legend">
          <span>
            <i className="lk" />
            average so far
          </span>
          {!f.early && (
            <span>
              <i className="lk ds" />
              at the same pace
            </span>
          )}
        </div>
      </div>
      <div className={`note ${f.out != null && !f.early ? "warn" : ""}`}>
        <Icon name={f.early ? "help" : f.out != null ? "warn" : "check"} />
        <span>
          <b>
            {f.early
              ? "Not enough data yet."
              : out != null
                ? out <= now
                  ? "At the pace of that reading, the limit is reached by now."
                  : `At this pace the limit is reached in ${duration(out - now)}, ${duration(w.resets_at - out)} before the reset.`
                : `At this pace about ${Math.round(f.end)}% is used by the reset.`}
          </b>{" "}
          <span className="mut">Estimate from the average since this limit began.{old && ` It uses the reading from ${duration(now - read)} ago. Type /usage in a chat for a new one.`}</span>
        </span>
      </div>
    </div>
  );
}

const main = (r: UsageRow) => r.tokens.output + r.tokens.input;

function group(rows: Row[], key: (r: Row) => string): [string, Row[]][] {
  const m = new Map<string, Row[]>();
  for (const r of rows) m.set(key(r), [...(m.get(key(r)) ?? []), r]);
  const total = (l: Row[]) => l.reduce((n, r) => n + main(r), 0);
  return [...m].sort((a, b) => total(b[1]) - total(a[1]));
}
const sum = (rows: Row[], of: (r: Row) => number) => rows.reduce((n, r) => n + of(r), 0);

/** Counts are kept by the hour, so "now" is this hour and the one before. */
function Draining({ rows, loaded }: { rows: Row[]; loaded: boolean }) {
  const now = rows.filter((r) => r.hour > Date.now() - 2 * HOUR);
  const total = sum(now, main);
  return (
    <div className="sec">
      <h3>What used it in the last hour or two</h3>
      <div className="list">
        {total ? (
          group(now, (r) => `${r.project}\n${r.model}`).map(([k, list]) => {
            const share = (sum(list, main) / total) * 100;
            const [project = "", model = ""] = k.split("\n");
            return (
              <div className="li drow use" key={k} title={shortPath(project)}>
                <span className="ell">{folderName(project)}</span>
                <span className="bar thin">
                  <i style={{ width: `${share}%`, background: "var(--purple)" }} />
                </span>
                <span className="fg2">{modelName(model)}</span>
                <span className="num">{Math.round(share)}%</span>
              </div>
            );
          })
        ) : (
          <div className="empty">{loaded ? "No replies on this account in that time." : "Loading…"}</div>
        )}
      </div>
    </div>
  );
}

type Span = "h24" | "d7" | "d30";
function Tokens({ rows }: { rows: Row[] }) {
  const [span, setSpan] = useState<Span>("d7");
  const pcs = useApp((s) => s.pcs);
  const n = span === "h24" ? 24 : span === "d7" ? 7 : 30;
  const midnight = new Date().setHours(0, 0, 0, 0);
  // Hours start on the UTC hour, like the stored ones; days on local midnight.
  const start = (i: number) => (span === "h24" ? Math.floor(Date.now() / HOUR) * HOUR - (n - 1 - i) * HOUR : midnight - (n - 1 - i) * DAY);
  const inSpan = rows.filter((r) => r.hour >= start(0));
  const models = group(inSpan, (r) => r.model).map(([m]) => m);
  const colour = (m: string) => `var(--${COLOURS[models.indexOf(m) % COLOURS.length]})`;
  const bars = Array.from({ length: n }, (_, i) => inSpan.filter((r) => r.hour >= start(i) && (i === n - 1 || r.hour < start(i + 1))));
  const top = nice(Math.max(...bars.map((b) => sum(b, main))));
  const total = sum(inSpan, main) || 1;
  const label = (i: number) =>
    new Date(start(i)).toLocaleString([], span === "h24" ? { hour: "2-digit", minute: "2-digit" } : { weekday: "short", day: "numeric", month: "short" });
  return (
    <div className="sec tokens">
      <div className="row wrap">
        <h3>Tokens by model</h3>
        <Segments<Span>
          label="Time range"
          value={span}
          options={[
            ["h24", "24 h"],
            ["d7", "7 d"],
            ["d30", "30 d"],
          ]}
          onChange={setSpan}
        />
      </div>
      <div className="row wrap totals">
        <span>
          Output <b>{count(sum(inSpan, (r) => r.tokens.output))}</b>
        </span>
        <span>
          Input <b>{count(sum(inSpan, (r) => r.tokens.input))}</b>
        </span>
        <span className="fg2">
          Cache write <b>{count(sum(inSpan, (r) => r.tokens.cache_write))}</b>
        </span>
        <span className="fg2">
          Cache read <b>{count(sum(inSpan, (r) => r.tokens.cache_read))}</b>
        </span>
      </div>
      <div className="legend">
        {models.map((m) => (
          <span key={m}>
            <i style={{ background: colour(m) }} />
            {modelName(m)} {count(sum(inSpan.filter((r) => r.model === m), main))}
          </span>
        ))}
        <span className="mut">Bars show output and input, 0 to {count(top)}</span>
      </div>
      <div className="ubars tall">
        {bars.map((b, i) => (
          <div
            className="ub"
            key={start(i)}
            title={`${label(i)}: ${models.map((m) => `${modelName(m)} ${count(sum(b.filter((r) => r.model === m), main))}`).join(" · ")}`}
          >
            {models.map((m) => (
              <i key={m} style={{ height: `${(sum(b.filter((r) => r.model === m), main) / top) * 100}%`, background: colour(m) }} />
            ))}
          </div>
        ))}
      </div>
      <div className="row mut s2">
        <span>{label(0)}</span>
        <span className="grow" />
        <span>{label(n - 1)}</span>
      </div>
      {inSpan.length ? (
        <>
          <h3>By project</h3>
          <div className="usecroll">
            <table>
              <thead>
                <tr>
                  <th>Project</th>
                  <th>PC</th>
                  <th>Models</th>
                  <th className="num">Output</th>
                  <th className="num">Input</th>
                  <th className="num">Cache read</th>
                  <th className="num">Share</th>
                </tr>
              </thead>
              <tbody>
                {group(inSpan, (r) => `${r.pc}\n${r.project}`).map(([k, list]) => (
                  <tr key={k}>
                    <td>
                      {folderName(list[0]?.project ?? "")}
                      <small className="mono">{shortPath(list[0]?.project ?? "")}</small>
                    </td>
                    <td className="fg2">{pcs.find((p) => p.id === list[0]?.pc)?.name}</td>
                    <td className="fg2">{[...new Set(list.map((r) => modelName(r.model)))].join(", ")}</td>
                    <td className="num">{count(sum(list, (r) => r.tokens.output))}</td>
                    <td className="num">{count(sum(list, (r) => r.tokens.input))}</td>
                    <td className="num mut">{count(sum(list, (r) => r.tokens.cache_read))}</td>
                    <td className="num">{((sum(list, main) / total) * 100).toFixed(1)}%</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </>
      ) : (
        <div className="empty">No replies on this account in that time.</div>
      )}
    </div>
  );
}
