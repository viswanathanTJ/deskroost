import { useEffect, useRef, useState } from "react";
import type { Clean, Found, Group, Kept, Manual, PlanInfo, PlanItem, PlanPage, Removed, Work } from "../../space";
import { useApp, useCurrentPc, usePcData } from "../../state";
import { bytes, Dialog, DialogHead, duration, Icon, Segments, StateMark, toast } from "../../ui";
import { useAsk } from "./spaceAsk";

const OLD_AFTER = 10 * 60_000;
const DAYS = ["14", "30", "90"] as const;
type Days = (typeof DAYS)[number];
const things = (n: number, one: string, many = `${one}s`) => `${n.toLocaleString()} ${n === 1 ? one : many}`;

export function CleanUp() {
  const { space } = usePcData();
  if (!space) return <div className="empty">Loading…</div>;
  return <Steps clean={space.clean} />;
}

function Steps({ clean }: { clean: Clean }) {
  const ask = useAsk();
  const pc = useCurrentPc();
  const { found, work, plan, result } = clean;
  const [picked, setPicked] = useState<Record<string, boolean>>({});
  // After a removal the choice starts again, so that nothing left out then is taken along later.
  const done = result?.at;
  useEffect(() => setPicked({}), [done]);
  const days = String(found?.days ?? 30);
  const look = (n: number) => void ask({ do: "look", days: n });
  const asked = useRef(false);
  useEffect(() => {
    if (asked.current) return;
    asked.current = true;
    if (!work && !plan && (!found || Date.now() - found.at > OLD_AFTER)) look(found?.days ?? 30);
  });
  const chosen = found?.groups.filter((g) => g.items > 0 && (picked[g.id] ?? g.preselect)) ?? [];
  return (
    <div className="sbody spclean">
      <div className="maxw">
        <div className="sec">
          <h2>Clean up {pc?.name}</h2>
          <p className="note">
            <Icon name="lock" />
            Nothing is deleted by itself. Pick what to clean, do a dry run to see the exact list, then confirm. What you confirm is gone for good, it
            does not go to the trash.
          </p>
          {clean.error && (
            <p className="note err" role="alert">
              <Icon name="warn" />
              {clean.error}
            </p>
          )}
          {result && <Result result={result} />}
        </div>
        {work && work.step !== "looking" ? (
          <Working work={work} cancel={() => void ask({ do: "cancel_clean" })} />
        ) : plan ? (
          <DryRun key={plan.id} plan={plan} groups={found?.groups ?? []} />
        ) : (
          <>
            <div className="sec sprows">
              <div className="setrow">
                <span className="two">
                  <span>Count as unused after</span>
                  <small>Applies to projects and app caches.</small>
                </span>
                <Segments<Days>
                  label="Count as unused after"
                  value={(DAYS as readonly string[]).includes(days) ? (days as Days) : "30"}
                  options={DAYS.map((d) => [d, `${d} days`])}
                  onChange={(d) => look(Number(d))}
                />
              </div>
            </div>
            {work && <Working work={work} cancel={() => void ask({ do: "cancel_clean" })} />}
            {found && (
              <div className={work ? "spold" : ""}>
                <div className="list">
                  {found.groups.map((g) => (
                    <GroupRow key={g.id} g={g} on={chosen.includes(g)} set={(on) => setPicked({ ...picked, [g.id]: on })} />
                  ))}
                  {!found.groups.length && <div className="empty">Nothing to clean up was found.</div>}
                </div>
                <div className="sec row wrap">
                  <button
                    className="btn pri"
                    disabled={!chosen.length || !!work}
                    onClick={() => void ask({ do: "dry_run", groups: chosen.map((g) => g.id), days: found.days })}
                  >
                    Dry run
                  </button>
                  <button className="btn" disabled={!!work} onClick={() => look(found.days)}>
                    <Icon name="refresh" />
                    Look again
                  </button>
                  <span className="mut s2">
                    {chosen.length} selected · up to {bytes(chosen.reduce((sum, g) => sum + g.bytes, 0))}
                  </span>
                </div>
                <ByHand found={found} />
              </div>
            )}
            {!found && !work && (
              <div className="empty spfirst">
                <button className="btn pri" onClick={() => look(30)}>
                  Look for things to clean up
                </button>
              </div>
            )}
          </>
        )}
      </div>
    </div>
  );
}

function Working({ work, cancel }: { work: Work; cancel(): void }) {
  const text = { looking: "Looking for things to clean up", dry_run: "Making the list, nothing is deleted", removing: "Deleting" }[work.step];
  const share = work.of_files ? Math.min(1, work.files / work.of_files) : null;
  return (
    <div className="sec row wrap">
      <span className="row grow wrap">
        <StateMark state="running" label={false} />
        <span role="status">{text}…</span>
        <span className="num mut">
          {things(work.files, "file")} · {bytes(work.bytes)}
        </span>
        {share !== null && (
          <span className="prog" role="progressbar" aria-label={text} aria-valuenow={Math.floor(share * 100)} aria-valuemin={0} aria-valuemax={100}>
            <i style={{ transform: `scaleX(${share})` }} />
          </span>
        )}
      </span>
      <button className="btn" onClick={cancel}>
        {work.step === "removing" ? "Stop" : "Cancel"}
      </button>
    </div>
  );
}

function GroupRow({ g, on, set }: { g: Group; on: boolean; set(on: boolean): void }) {
  return (
    <label className={`li spgroup ${g.items ? "" : "dimrow"}`}>
      <span className="two">
        <span>{g.name}</span>
        <small>{g.after}</small>
        <small className="mono">{g.place}</small>
        {g.left_out > 0 && (
          <small className="c-amber">
            {things(g.left_out, "item")} {g.left_out === 1 ? "stays" : "stay"}: in use, or with a git folder inside
          </small>
        )}
      </span>
      <span className="num fg2">
        {bytes(g.bytes)}
        <small className="mut">{things(g.items, "item")}</small>
      </span>
      <input type="checkbox" className="chk" checked={on} disabled={!g.items} onChange={(e) => set(e.target.checked)} />
    </label>
  );
}

function ByHand({ found }: { found: Found }) {
  if (!found.manual.length) return null;
  return (
    <div className="sec">
      <h3>Clean these yourself</h3>
      <p className="hint">DeskRoost never runs these. Copy the command into a terminal if you want it.</p>
      <div className="sprows">
        {found.manual.map((m) => (
          <HandRow key={m.name} m={m} />
        ))}
      </div>
    </div>
  );
}
function HandRow({ m }: { m: Manual }) {
  const copy = () =>
    navigator.clipboard.writeText(m.command).then(
      () => toast("Command copied", "ok"),
      () => toast("The browser did not allow copying. Select the command instead.", "err"),
    );
  return (
    <div className="setrow">
      <span className="two">
        <span>{m.name}</span>
        <small>{m.about}</small>
        <code className="mono">{m.command}</code>
      </span>
      <span className="num fg2">{m.bytes === null ? <small className="mut">size not readable</small> : bytes(m.bytes)}</span>
      <button className="btn" aria-label={`Copy ${m.command}`} onClick={() => void copy()}>
        <Icon name="copy" />
        <span className="only-d">Copy</span>
      </button>
    </div>
  );
}

const Stays = ({ kept, total }: { kept: Kept[]; total: number }) => (
  <ul className="spkept">
    {kept.map((k) => (
      <li key={k.path}>
        <span className="mono">{k.path}</span> <span className="mut">{k.why}</span>
      </li>
    ))}
    {total > kept.length && <li className="mut">and {(total - kept.length).toLocaleString()} more</li>}
  </ul>
);

function Result({ result: r }: { result: Removed }) {
  return (
    <div className={`note ${r.cancelled || r.kept_total ? "warn" : "ok"} spresult`} role="status">
      <Icon name={r.cancelled || r.kept_total ? "warn" : "check"} />
      <div>
        <b>{r.cancelled ? `Stopped. ${bytes(r.freed)} were freed before that.` : `${bytes(r.freed)} freed.`}</b>{" "}
        {things(r.files, "file")} deleted, {things(r.items, "item")} completely.
        {r.cancelled && " One item may be only partly deleted. If it belongs to a project, install or build it again."}
        {r.kept_total > 0 && (
          <>
            <div>{r.kept_total === 1 ? "This stayed:" : `${r.kept_total.toLocaleString()} things stayed:`}</div>
            <Stays kept={r.kept} total={r.kept_total} />
          </>
        )}
      </div>
    </div>
  );
}

function DryRun({ plan, groups }: { plan: PlanInfo; groups: Group[] }) {
  const ask = useAsk();
  const phone = useApp((s) => s.phone);
  const [first, setFirst] = useState<PlanPage | null>(null);
  const [items, setItems] = useState<PlanItem[]>([]);
  const [skip, setSkip] = useState<ReadonlySet<number>>(new Set());
  const [sure, setSure] = useState(false);
  const load = async (from: number) => {
    const r = await ask({ do: "plan", id: plan.id, from });
    if (r?.is !== "plan") return;
    if (from === 0) setFirst(r.data);
    // Two answers for the same part count once.
    setItems((have) => [...have.slice(0, from), ...r.data.items]);
  };
  useEffect(() => void load(0), []);
  const out = items.filter((i) => skip.has(i.number));
  const left = {
    items: plan.items - out.length,
    files: plan.files - out.reduce((sum, i) => sum + i.files, 0),
    bytes: plan.bytes - out.reduce((sum, i) => sum + i.bytes, 0),
  };
  const toggle = (n: number, on: boolean) => {
    const next = new Set(skip);
    if (on) next.delete(n);
    else next.add(n);
    setSkip(next);
  };
  const total = `${things(left.items, "item")}, ${bytes(left.bytes)}`;
  return (
    <div className="sec">
      <h3>Dry run: nothing is deleted yet</h3>
      {first && plan.items === 0 && <div className="empty">There is nothing to delete in these groups.</div>}
      {!first && <div className="skel" />}
      <div className="spplan">
        {plan.groups.map((id) => {
          const mine = items.filter((i) => i.group === id);
          if (!mine.length) return null;
          return (
            <section key={id} aria-label={groups.find((g) => g.id === id)?.name ?? id}>
              <h4>{groups.find((g) => g.id === id)?.name ?? id}</h4>
              {mine.map((i) => (
                <label key={i.number} className={`li ${skip.has(i.number) ? "dimrow" : ""}`}>
                  <span className="two">
                    <span className="mono sppath">{i.path}</span>
                    <small>
                      {things(i.files, "file")}
                      {i.last_used !== null && ` · unchanged for ${duration(Date.now() - i.last_used)}`}
                    </small>
                  </span>
                  <span className="num fg2">{bytes(i.bytes)}</span>
                  <input
                    type="checkbox"
                    className="chk"
                    aria-label={`Delete ${i.path}`}
                    checked={!skip.has(i.number)}
                    onChange={(e) => toggle(i.number, e.target.checked)}
                  />
                </label>
              ))}
            </section>
          );
        })}
        {items.length > 0 && items.length < plan.items && (
          <button className="btn" onClick={() => void load(items.length)}>
            Show more ({(plan.items - items.length).toLocaleString()} left)
          </button>
        )}
      </div>
      {plan.shared > 0 && (
        <p className="hint">
          {bytes(plan.shared)} more belong to files that other folders also use. They stay on the drive, so they are not counted.
        </p>
      )}
      {first && first.left_out_total > 0 && (
        <details className="more">
          <summary>{things(first.left_out_total, "item")} will not be touched</summary>
          <Stays kept={first.left_out} total={first.left_out_total} />
        </details>
      )}
      <div className="row wrap spgo">
        <button className="btn dan" disabled={!first || !left.items} onClick={() => setSure(true)}>
          <Icon name="trash" />
          Delete {total}…
        </button>
        <button className="btn" onClick={() => void ask({ do: "drop_plan" })}>
          Change selection
        </button>
      </div>
      {sure && (
        <Dialog label="Delete for good?" onClose={() => setSure(false)}>
          <DialogHead title="Delete for good?" onClose={() => setSure(false)} />
          <div className="sec spsure">
            <p>
              This deletes {things(left.items, "item")} with {things(left.files, "file")} and frees about {bytes(left.bytes)}. It cannot be undone.
            </p>
            <p className="hint">Anything that changed since the dry run stays, and you see a list of it.</p>
            <div className="row wrap">
              <button
                className="btn dan fill"
                onClick={() => {
                  setSure(false);
                  void ask({ do: "remove", id: plan.id, skip: [...skip] });
                }}
              >
                Delete {bytes(left.bytes)}
              </button>
              <button className="btn" autoFocus={!phone} onClick={() => setSure(false)}>
                Keep everything
              </button>
            </div>
          </div>
        </Dialog>
      )}
    </div>
  );
}
