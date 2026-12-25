// The readings in the top bar, as chosen in Settings, and the alert zone for those that are off.

import { useEffect, useRef } from "react";
import { BAR_ITEMS, type Bar, type BarId, type BarItem, type BarSide, isProblem, levelOf } from "./bar";
import { openOverlay } from "./keys";
import type { Limits, Sample } from "./proto";
import { drivePercent, fullest, limitNow, limitsInView, memPercent, memUsed, netSpeed, partName, resetTime, swapPercent, useWarnings } from "./shell";
import { useApp, usePcData } from "./state";
import { bytes, Icon, level, mbits, percent } from "./ui";

interface Reading {
  item: BarItem;
  name: string;
  value: number | null;
  text: string;
  title: string;
  level: "" | "warn" | "crit";
  /** When a limit starts again. */
  ends?: string | null;
  /** Down and up, for the network. */
  speeds?: [string, string, string];
}

export const inUnit = (speed: Bar["speed"], v: number | null): string => (v == null ? "–" : speed === "bits" ? mbits(v) : (v / 1e6).toFixed(1));

function useReadings() {
  const { sample, power } = usePcData();
  const pc = useApp((s) => s.pc);
  const bar = useApp((s) => s.look.bar);
  const limits = useApp(limitsInView);
  const fullAt = bar.items.find((i) => i.id === "disk")?.at;
  const { hot, full } = useWarnings(sample, fullAt);
  const before = useRef<{ pc: string | null; ids: Set<BarId> }>({ pc: null, ids: new Set() });
  const battery = power?.awake.battery ?? null;
  const disk = full[0] ?? fullest(sample);

  const read = (item: BarItem): Reading | null => {
    const as = (value: number | null, title: string, more: Partial<Reading> = {}): Reading => ({
      item,
      name: BAR_ITEMS[item.id].short,
      value,
      text: percent(value),
      title,
      level: levelOf(item, value, battery?.in_use),
      ...more,
    });
    const s: Sample | null = sample;
    switch (item.id) {
      case "cpu":
        return as(s?.cpu_percent ?? null, "Processor");
      case "ram":
        return as(memPercent(s), s ? `Memory: ${bytes(memUsed(s))} of ${bytes(s.mem_total)}` : "Memory");
      case "swap":
        return s && swapPercent(s) != null ? as(swapPercent(s), `Swap: ${bytes(s.swap_used)} of ${bytes(s.swap_total)}`) : null;
      case "disk":
        return disk && as(drivePercent(disk), full.length ? `Nearly full: ${full.map((d) => `${d.mount} ${percent(drivePercent(d))}`).join(", ")}` : `${disk.mount}: ${bytes(disk.available)} free`);
      case "net": {
        const unit = bar.speed === "bits" ? "Mbit/s" : "MB/s";
        const down = inUnit(bar.speed, netSpeed(s, "rx_bps"));
        const up = inUnit(bar.speed, netSpeed(s, "tx_bps"));
        return as(null, `Network: receiving ${down} and sending ${up} ${unit}`, { speeds: [down, up, unit] });
      }
      case "temp": {
        const top = hot[0];
        const value = top?.value ?? s?.cpu_temp_c ?? s?.temps[0]?.value ?? null;
        if (value == null) return null;
        const title = top ? `Too hot: ${hot.map((t) => `${t.name} ${Math.round(t.value)} °C`).join(", ")}` : "Processor temperature";
        return as(value, title, { text: `${Math.round(value)} °C`, name: top ? `${partName(top.name)} temp` : "Temp", level: top ? (top.crit ? "crit" : "warn") : "" });
      }
      case "battery":
        return battery && as(battery.percent, battery.in_use ? "Battery, in use" : "Battery, plugged in");
      case "five": {
        const ends = resetTime(limits?.five_hour);
        return limits && as(limitNow(limits.five_hour), `Claude: used of the 5-hour limit${ends ? `. It starts again at ${ends}` : ""}`, { ends });
      }
      case "week":
        return limits && as(limitNow(limits.seven_day), "Claude: used of the weekly limit");
    }
  };
  const all = bar.items.flatMap((i) => read(i) ?? []);
  const had = before.current.pc === pc ? before.current.ids : new Set<BarId>();
  const bad = all.filter((r) => (r.item.id === "temp" ? hot.length > 0 : r.item.id === "disk" ? full.length > 0 || isProblem(r.item, r.value, had.has("disk")) : isProblem(r.item, r.value, had.has(r.item.id), battery?.in_use)));
  useEffect(() => {
    before.current = { pc, ids: new Set(bad.map((r) => r.item.id)) };
  });
  const zone = bar.zone.show
    ? bad.filter((r) => !r.item.show).map((r) => ({ ...r, level: r.level === "crit" ? ("crit" as const) : ("warn" as const), item: { ...r.item, name: true, style: "number" as const } }))
    : [];
  return { bar, shown: all.filter((r) => r.item.show), zone };
}

function Item({ r, lines, onClick }: { r: Reading; lines: Bar["lines"]; onClick: React.MouseEventHandler<HTMLElement> }) {
  const { item, speeds } = r;
  const claude = item.id === "five" || item.id === "week";
  return (
    <button className={`met ${r.level} ${claude ? "umet" : ""}`} data-bar={item.id} title={r.title} aria-label={speeds ? r.title : `${BAR_ITEMS[item.id].label} ${r.text}${r.ends ? `, resets at ${r.ends}` : ""}`} aria-haspopup="dialog" onClick={onClick}>
      {item.icon && <Icon name={BAR_ITEMS[item.id].icon} />}
      <span className="mp">
        {item.name && <span className="ml">{r.name}</span>}
        {speeds ? (
          <span className={`spd ${lines}`}>
            <b className="mv">↓ {speeds[0]}{lines === "two" && <i> {speeds[2]}</i>}</b>
            <b className="mv">↑ {speeds[1]}{lines === "two" && <i> {speeds[2]}</i>}</b>
            {lines === "one" && <span className="ml unit">{speeds[2]}</span>}
          </span>
        ) : (
          <>
            {item.style !== "number" && (
              <span className="mbar">
                <i style={{ width: `${Math.min(100, r.value ?? 0)}%` }} />
              </span>
            )}
            {item.style !== "bar" && (
              <b className="mv pc">
                {r.text}
                {r.level ? " !" : ""}
              </b>
            )}
            {r.ends && <span className="mre">↻ {r.ends}</span>}
          </>
        )}
      </span>
    </button>
  );
}

export function TopItems({ onClick }: { onClick: React.MouseEventHandler<HTMLElement> }) {
  const { bar, shown, zone } = useReadings();
  const side = (at: BarSide) => {
    const alerts = bar.zone.place === at ? zone : [];
    const items = shown.filter((r) => r.item.side === at);
    const alarm = alerts.length > 0 && (
      <span className="zone" role="group" aria-label="Alerts">
        <Icon name="warn" />
        {alerts.map((r) => (
          <Item key={r.item.id} r={r} lines={bar.lines} onClick={onClick} />
        ))}
      </span>
    );
    return (
      <div className={`mets ${at}`} role="group" aria-label={at === "left" ? "This PC right now" : `This PC right now, ${at}`}>
        {/* At the outer end: a narrow window leaves out the last items, never the alerts. */}
        {at !== "right" && alarm}
        {items.map((r) => (
          <Item key={r.item.id} r={r} lines={bar.lines} onClick={onClick} />
        ))}
        {at === "right" && alarm}
      </div>
    );
  };
  const used = new Set<BarSide>([...shown.map((r) => r.item.side), ...(zone.length ? [bar.zone.place] : [])]);
  return (
    <>
      {side("left")}
      {used.has("centre") && side("centre")}
      {(used.has("centre") || used.has("right")) && side("right")}
    </>
  );
}

const COLOUR = { "": "var(--cyan)", warn: "var(--amber)", crit: "var(--red)" };
/** One small bar per reading. A temperature and what is in the alert zone are written out, or with `tight` only a sign. */
export function PhoneItems({ onClick, tight = false }: { onClick: React.MouseEventHandler<HTMLElement>; tight?: boolean }) {
  const { sample } = usePcData();
  const { shown, zone } = useReadings();
  const speed = (way: "rx_bps" | "tx_bps") => ({ v: Math.min(100, Math.log10(1 + ((netSpeed(sample, way) ?? 0) * 8) / 1e6) * 45), l: "" as const });
  const small = shown.filter((r) => r.item.id !== "five" && r.item.id !== "week");
  const bars = small.flatMap((r) => (r.item.id === "temp" ? [] : r.speeds ? [speed("rx_bps"), speed("tx_bps")] : [{ v: r.value ?? 0, l: r.level }]));
  const words = [...zone, ...small.filter((r) => r.item.id === "temp")];
  const wide = Math.max(8, bars.length * 10 - 2);
  const says = [...small, ...zone].map((r) => (r.speeds ? r.title : `${BAR_ITEMS[r.item.id].label} ${r.text}`)).join(", ");
  return (
    <button className="pmet" aria-haspopup="dialog" aria-label={`${says || "This PC right now"}. Show detail`} onClick={onClick}>
      {tight && zone.length > 0 && <Icon name="warn" className={zone.some((r) => r.level === "crit") ? "c-red" : "c-amber"} />}
      {!tight && words.slice(0, 2).map((r) => (
        <b key={r.item.id} className={r.level === "crit" ? "c-red" : r.level ? "c-amber" : "fg2"}>
          {r.item.id === "temp" ? r.text.replace(" ", "") : `${r.name} ${r.text}`}
        </b>
      ))}
      {!tight && words.length > 2 && <b className="c-red">+{words.length - 2}</b>}
      {bars.length > 0 ? (
        <svg viewBox={`0 0 ${wide} 24`} style={{ width: wide }} aria-hidden="true">
          {bars.map(({ v, l }, i) => {
            const h = Math.max(2, v * 0.22);
            return (
              <g key={i}>
                <rect x={1 + i * 10} y="1" width="6" height="22" rx="2" fill="var(--s3)" />
                <rect x={1 + i * 10} y={23 - h} width="6" height={h} rx="2" fill={COLOUR[l]} />
              </g>
            );
          })}
        </svg>
      ) : (
        (tight ? zone : words).length === 0 && <Icon name="gauge" />
      )}
    </button>
  );
}

/** Under the message box of a phone, where the top bar is hidden: Claude's limits, and the small bars of the top bar. */
export function PhoneUsage() {
  const limits = useApp(limitsInView);
  // A limit that starts again changes by itself: every new reading of the PC draws this again.
  usePcData();
  const one = (short: string, long: string, w: Limits["five_hour"], clock = false) => {
    const used = limitNow(w);
    const ends = clock ? resetTime(w) : null;
    const l = level(used);
    return (
      <span className="tuse1" aria-label={used == null ? `${long}: no current reading` : `${long} ${percent(used)} used${ends ? `, resets at ${ends}` : ""}`} role="text">
        <span>{short}</span>
        <b className={l === "crit" ? "c-red" : l === "warn" ? "c-amber" : ""}>
          {percent(used)}
          {l && " !"}
        </b>
        {ends && <span>↻ {ends}</span>}
      </span>
    );
  };
  const show = () => openOverlay("vitals");
  return (
    <div className="tuse">
      <button aria-haspopup="dialog" onClick={show}>
        {limits ? (
          <>
            {one("5h", "5-hour limit", limits.five_hour, true)}
            {one("Week", "Weekly limit", limits.seven_day)}
          </>
        ) : (
          "Claude limits not known yet"
        )}
      </button>
      <PhoneItems onClick={show} tight />
    </div>
  );
}
