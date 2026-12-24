// Settings of the top bar: what it shows, where and how, and from when something is a problem.

import { useRef } from "react";
import { BAR, BAR_ITEMS, type Bar, type BarId, type BarItem, type BarSide, changeItem, moveItem } from "../bar";
import { getState, setLook, useApp } from "../state";
import { Icon, Segments, Switch } from "../ui";

const SIDES: [BarSide, string][] = [
  ["left", "Left"],
  ["centre", "Centre"],
  ["right", "Right"],
];
/** Always from the newest state: two changes can come before the page is drawn again. */
const put = (change: (bar: Bar) => Bar) => setLook({ bar: change(getState().look.bar) });

export function BarSettings() {
  const bar = useApp((s) => s.look.bar);
  const phone = useApp((s) => s.phone);
  const dragged = useRef<BarId | null>(null);
  const change = (id: BarId, c: Partial<BarItem>) => put((b) => changeItem(b, id, c));
  const plain = bar.items.every((i) => !i.icon && !i.name);
  return (
    <section className="sec bars">
      <h2>Top bar</h2>
      <p className="hint">Changes show at once in the bar above. They are saved in this browser.{phone && " Position, icon, name and style count on a computer; a phone shows small bars."}</p>
      <div className="bart">
        {!phone && (
          <div className="barr barh" aria-hidden="true">
            <span />
            <span>Item</span>
            <span>Show</span>
            <span>Icon</span>
            <span>Name</span>
            <span>Style</span>
            <span>Position</span>
            <span>Alert at</span>
            <span>Order</span>
          </div>
        )}
        {bar.items.map((i, n) => {
          const { label } = BAR_ITEMS[i.id];
          return (
            <div
              className={`barr ${i.show ? "" : "off"}`}
              key={i.id}
              role="group"
              aria-label={label}
              data-item={i.id}
              onDragOver={(e) => {
                if (!dragged.current) return;
                e.preventDefault();
                if (dragged.current !== i.id) put((b) => (dragged.current ? moveItem(b, dragged.current, n) : b));
              }}
              onDrop={(e) => e.preventDefault()}
            >
              {!phone && (
                <span
                  className="grip"
                  title="Drag to move"
                  aria-hidden="true"
                  draggable
                  onDragStart={(e) => {
                    dragged.current = i.id;
                    e.dataTransfer.effectAllowed = "move";
                    e.dataTransfer.setData("text/plain", label);
                    const row = e.currentTarget.parentElement;
                    if (row) e.dataTransfer.setDragImage(row, 12, 20);
                  }}
                  onDragEnd={() => {
                    dragged.current = null;
                  }}
                />
              )}
              <span className="bl">{label}</span>
              <Switch on={i.show} label={`Show ${label}`} onChange={(show) => change(i.id, { show })} />
              {!phone && (
                <>
                  <Switch on={i.icon} label={`Icon for ${label}`} onChange={(icon) => change(i.id, { icon })} />
                  <Switch on={i.name} label={`Name for ${label}`} onChange={(name) => change(i.id, { name })} />
                  {i.id === "net" || i.id === "temp" ? (
                    <span />
                  ) : (
                    <select className="inp" aria-label={`Style of ${label}`} value={i.style} onChange={(e) => change(i.id, { style: e.target.value as BarItem["style"] })}>
                      <option value="number">Number</option>
                      <option value="bar">Bar</option>
                      <option value="both">Both</option>
                    </select>
                  )}
                  <Segments label={`Position of ${label}`} value={i.side} options={SIDES} onChange={(side) => change(i.id, { side })} />
                </>
              )}
              {i.id === "net" ? (
                <span className="mut at">never</span>
              ) : i.id === "temp" ? (
                <span className="mut at" title="CPU, graphics and Wi-Fi 85 °C, RAM 80 °C, NVMe drive 70 °C, other drives 60 °C, battery 50 °C">
                  by part
                </span>
              ) : (
                <label className="at" title={i.id === "battery" ? "An alert when the battery is in use and has this much or less" : "An alert from this value on"}>
                  <Limit key={i.at} value={i.at} label={`Alert for ${label}`} onChange={(at) => change(i.id, { at })} />
                  {i.id === "battery" ? "% left" : "%"}
                </label>
              )}
              <span className="ord">
                <button className="btn ghost icon" aria-label={`Move ${label} up`} disabled={n === 0} onClick={() => put((b) => moveItem(b, i.id, n - 1))}>
                  <Icon name="chevd" className="turn" />
                </button>
                <button className="btn ghost icon" aria-label={`Move ${label} down`} disabled={n === bar.items.length - 1} onClick={() => put((b) => moveItem(b, i.id, n + 1))}>
                  <Icon name="chevd" />
                </button>
              </span>
            </div>
          );
        })}
      </div>
      <div className="list rows">
        <div className="li wrap">
          <span className="two grow">
            <span>Alert zone</span>
            <small>Items that are off come back here while they are at their alert limit, and go when it is over. For the disk, the system and home drives count.</small>
          </span>
          {bar.zone.show && !phone && <Segments label="Position of the alert zone" value={bar.zone.place} options={SIDES} onChange={(place) => put((b) => ({ ...b, zone: { ...b.zone, place } }))} />}
          <Switch on={bar.zone.show} label="Alert zone" onChange={(show) => put((b) => ({ ...b, zone: { ...b.zone, show } }))} />
        </div>
        {!phone && (
          <>
            <div className="li wrap">
              <span className="grow">Speed unit</span>
              <Segments
                label="Speed unit"
                value={bar.speed}
                options={[
                  ["bits", "Mbit/s"],
                  ["bytes", "MB/s"],
                ]}
                onChange={(speed) => put((b) => ({ ...b, speed }))}
              />
            </div>
            <div className="li wrap">
              <span className="grow">Speed lines</span>
              <Segments
                label="Speed lines"
                value={bar.lines}
                options={[
                  ["one", "One"],
                  ["two", "Two"],
                ]}
                onChange={(lines) => put((b) => ({ ...b, lines }))}
              />
            </div>
          </>
        )}
        <div className="li wrap">
          <span className="grow" />
          {!phone && (
            <button className="btn" onClick={() => put((b) => ({ ...b, items: b.items.map((i) => ({ ...i, icon: false, name: plain })) }))}>
              {plain ? "Show names" : "Hide icons and names"}
            </button>
          )}
          <button className="btn" disabled={bar === BAR} onClick={() => put(() => BAR)}>
            Back to standard
          </button>
        </div>
      </div>
    </section>
  );
}

function Limit({ value, label, onChange }: { value: number; label: string; onChange(v: number): void }) {
  const save = (el: HTMLInputElement) => {
    const v = Math.round(Number(el.value));
    if (el.value && v >= 1 && v <= 100) {
      if (v !== value) onChange(v);
    } else el.value = String(value);
  };
  return (
    <input
      className="inp"
      type="number"
      inputMode="numeric"
      min={1}
      max={100}
      defaultValue={value}
      aria-label={`${label}, in percent`}
      onBlur={(e) => save(e.currentTarget)}
      onKeyDown={(e) => e.key === "Enter" && save(e.currentTarget)}
    />
  );
}
