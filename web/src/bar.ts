// What the top bar shows, in which order and how. The choice is kept in this browser.

export type BarId = "cpu" | "ram" | "swap" | "disk" | "net" | "temp" | "battery" | "five" | "week";
export type BarSide = "left" | "centre" | "right";
export interface BarItem {
  id: BarId;
  show: boolean;
  icon: boolean;
  name: boolean;
  style: "number" | "bar" | "both";
  side: BarSide;
  /** Percent from which this is a problem, or °C of the processor. For the battery it is the other way round: this or less. */
  at: number;
}
export interface Bar {
  items: BarItem[];
  /** Shows what is off in the bar, for as long as it is a problem. */
  zone: { show: boolean; place: BarSide };
  speed: "bits" | "bytes";
  lines: "one" | "two";
}

interface About {
  label: string;
  /** In the bar itself. */
  short: string;
  icon: string;
  /** Turns amber from here, `at` permitting. */
  amber: number;
}
export const BAR_ITEMS: Record<BarId, About> = {
  cpu: { label: "CPU", short: "CPU", icon: "cpu", amber: 75 },
  ram: { label: "RAM", short: "RAM", icon: "ram", amber: 75 },
  swap: { label: "Swap", short: "Swap", icon: "swap", amber: 50 },
  net: { label: "Network speed", short: "Net", icon: "wifi", amber: 0 },
  disk: { label: "Disk", short: "Disk", icon: "disk", amber: 80 },
  temp: { label: "Temperature", short: "Temp", icon: "temp", amber: 0 },
  battery: { label: "Battery", short: "Battery", icon: "power", amber: 0 },
  five: { label: "Claude, 5 hours", short: "5h", icon: "gauge", amber: 80 },
  week: { label: "Claude, week", short: "Week", icon: "gauge", amber: 80 },
};
const item = (id: BarId, at: number, more: Partial<BarItem> = {}): BarItem => ({ id, show: true, icon: false, name: true, style: "number", side: "left", at, ...more });
export const BAR: Bar = {
  items: [
    item("cpu", 95),
    item("ram", 90),
    item("swap", 80),
    item("net", 0),
    item("five", 90, { icon: true }),
    item("week", 90),
    item("disk", 90, { show: false }),
    item("temp", 80, { show: false }),
    item("battery", 15, { show: false }),
  ],
  zone: { show: true, place: "right" },
  speed: "bits",
  lines: "one",
};

/** Repairs a saved bar: items that a newer version added come last, unknown ones go. */
export function readBar(kept: Partial<Bar> | undefined): Bar {
  const seen = new Set<string>();
  const items = (kept?.items ?? []).flatMap((i) => {
    const base = BAR.items.find((b) => b.id === i.id);
    if (!base || seen.has(i.id)) return [];
    seen.add(i.id);
    // The temperature had no limit of its own at first, and 0 was kept.
    return [{ ...base, ...i, at: i.at || base.at }];
  });
  return { ...BAR, ...kept, zone: { ...BAR.zone, ...kept?.zone }, items: [...items, ...BAR.items.filter((b) => !seen.has(b.id))] };
}
export const changeItem = (bar: Bar, id: BarId, change: Partial<BarItem>): Bar => ({
  ...bar,
  items: bar.items.map((i) => (i.id === id ? { ...i, ...change } : i)),
});
/** Puts an item where another one is now. */
export function moveItem(bar: Bar, id: BarId, to: number): Bar {
  const items = bar.items.filter((i) => i.id !== id);
  const moved = bar.items.find((i) => i.id === id);
  if (!moved || to < 0 || to >= bar.items.length) return bar;
  items.splice(to, 0, moved);
  return { ...bar, items };
}

/** An item in the alert zone stays until it is this much better, or it would come and go all the time. */
const BETTER = 5;
export function levelOf(i: BarItem, value: number | null, drains = false): "" | "warn" | "crit" {
  if (value == null || i.id === "net" || i.id === "temp") return "";
  if (i.id === "battery") return drains && value <= i.at ? "crit" : "";
  return value >= i.at ? "crit" : value >= BAR_ITEMS[i.id].amber ? "warn" : "";
}
export function isProblem(i: BarItem, value: number | null, before: boolean, drains = false): boolean {
  if (value == null || i.id === "net" || i.id === "temp") return false;
  const more = before ? BETTER : 0;
  return i.id === "battery" ? drains && value <= i.at + more : value >= i.at - more;
}
