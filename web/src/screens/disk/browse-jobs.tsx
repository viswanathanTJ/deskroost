import { useEffect, useState, useSyncExternalStore } from "react";
import { items, type Job, nameOf, shown } from "../../files";
import { answerUpload, ask, clearUploads, getUploads, isActive, onUploads, sentence, stopAll, stopUpload, type Upload } from "../../files-api";
import type { PcId } from "../../proto";
import { bytes, Icon, shortPath, toast } from "../../ui";
import { type Clash, ClashDialog } from "./browse-dialogs";

export const useUploads = () => useSyncExternalStore(onUploads, getUploads);

const DOING = { copy: "Copying", move: "Moving", trash: "Moving to trash:", delete: "Deleting" };
const DONE = { copy: "Copied", move: "Moved", trash: "Moved to trash:", delete: "Deleted" };
/** Of the ones that went well only the newest is news. */
const worthShowing = (j: Job, i: number, all: Job[]) => !(j.status.is === "done" && !j.failed) || i === all.length - 1;
const ended = (j: Job) => j.status.is === "done" || j.status.is === "cancelled";

function what(j: Job): string {
  const things = j.items === 1 ? `“${shown(j.first)}”` : items(j.items);
  const to = j.to ? ` to ${shown(shortPath(j.to))}` : "";
  if (j.status.is === "cancelled") return `Stopped: ${DOING[j.kind].toLowerCase()} ${things}${to}`;
  if (j.status.is !== "done") return `${DOING[j.kind]} ${things}${to}`;
  if (!j.failed) return `${DONE[j.kind]} ${things}${to}`;
  return j.failed === j.items ? `Not done: ${DOING[j.kind].toLowerCase()} ${things}${to}` : `${DONE[j.kind]} ${items(j.items - j.failed)} of ${j.items}${to}`;
}
function howFar(j: Job): string {
  if (j.status.is === "counting") return "counting…";
  // Empty files have no bytes to count.
  if (!j.total) return "";
  return j.bytes ? `${bytes(j.done)} of ${bytes(j.total)}` : `${j.done.toLocaleString("en")} of ${j.total.toLocaleString("en")}`;
}

/** Copies, moves, deletes and uploads that run or need a look, and the question when a name is taken. */
export function Work({ pc, jobs }: { pc: PcId; jobs: Job[] }) {
  const uploads = useUploads().filter((u) => u.pc === pc);
  const [later, setLater] = useState<string | null>(null);
  const tell = (e: unknown) => toast(sentence(e), "err");
  const clashes = [...jobs.flatMap((j) => jobClash(pc, j, tell)), ...uploads.flatMap((u) => uploadClash(u, uploads))];
  const clash = clashes[0];
  const active = uploads.filter(isActive);
  const failed = uploads.filter((u) => u.state === "failed");
  const doneUploads = uploads.filter((u) => u.state === "done").length;
  useEffect(() => {
    if (!uploads.length || active.length || failed.length) return;
    const t = setTimeout(clearUploads, 10_000);
    return () => clearTimeout(t);
  }, [uploads.length, active.length, failed.length]);
  const counted = uploads.filter((u) => u.state !== "stopped");
  const sent = counted.reduce((n, u) => n + u.sent, 0);
  const size = counted.reduce((n, u) => n + u.file.size, 0);
  if (!jobs.length && !counted.length) return null;
  return (
    <div className="brwork" role="region" aria-label="File operations">
      {counted.length > 0 && (
        <div className="brjob">
          <Icon name={active.length ? "up" : failed.length ? "warn" : "check"} className={active.length ? "c-blue" : failed.length ? "c-amber" : "c-green"} />
          <span className="ell grow">
            {active.length
              ? counted.length === 1
                ? `Uploading “${shown(counted[0]?.file.name ?? "")}”`
                : `Uploading ${doneUploads + 1} of ${counted.length} files`
              : `Uploaded ${doneUploads} ${doneUploads === 1 ? "file" : "files"}${failed.length ? `, ${failed.length} failed` : ""}`}
          </span>
          {active.length > 0 && <Bar part={size ? sent / size : 0} />}
          <span className="num fg2">{active.length ? `${bytes(sent)} of ${bytes(size)}` : ""}</span>
          <button className="btn sm" onClick={active.length ? stopAll : clearUploads}>
            {active.length ? (counted.length === 1 ? "Cancel" : "Cancel all") : "Dismiss"}
          </button>
          {counted.length > 1 &&
            active
              .filter((u) => u.state !== "waiting")
              .map((u) => (
                <div className="brsub" key={u.key}>
                  <bdi className="ell grow">{shown(u.file.name)}</bdi>
                  <span className="num fg2">{u.state === "asking" ? "waits for your choice" : `${Math.round((u.sent / (u.file.size || 1)) * 100)}%`}</span>
                  <button className="btn ghost icon" aria-label={`Cancel ${shown(u.file.name)}`} onClick={() => stopUpload(u.key)}>
                    <Icon name="x" />
                  </button>
                </div>
              ))}
          {failed.slice(0, 5).map((u) => (
            <div className="brsub c-red" key={u.key}>
              “{shown(u.file.name)}”: {u.error}
            </div>
          ))}
        </div>
      )}
      {jobs.filter(worthShowing).map((j) => (
        <div className="brjob" key={j.id}>
          <Icon
            name={!ended(j) ? (j.kind === "copy" ? "copy" : j.kind === "move" ? "swap" : "trash") : j.failed ? "warn" : j.status.is === "done" ? "check" : "stop"}
            className={!ended(j) ? "c-blue" : j.failed ? "c-amber" : j.status.is === "done" ? "c-green" : "mut"}
          />
          <span className="ell grow" title={what(j)} role="status">
            {what(j)}
          </span>
          {!ended(j) && j.status.is !== "asking" && !!j.total && <Bar part={j.done / j.total} />}
          {j.status.is === "asking" ? <span className="c-amber">waits for your choice</span> : !ended(j) && <span className="num fg2">{howFar(j)}</span>}
          {j.status.is === "asking" && later === `job ${j.id}` && (
            <button className="btn sm" onClick={() => setLater(null)}>
              Choose…
            </button>
          )}
          <button className="btn sm" onClick={() => void ask(pc, { do: "cancel", job: j.id }, "done").catch(tell)}>
            {ended(j) ? "Dismiss" : "Cancel"}
          </button>
          {j.problems.map((text) => (
            <div className="brsub c-red" key={text}>
              {shown(text)}
            </div>
          ))}
          {j.failed > j.problems.length && <div className="brsub mut">and {j.failed - j.problems.length} more</div>}
        </div>
      ))}
      {clash && later !== clash.id && <ClashDialog key={`${clash.id} ${clash.name}`} clash={clash} onClose={() => setLater(clash.id)} />}
      {clash?.id.startsWith("upload") && later === clash.id && (
        <button className="btn sm" onClick={() => setLater(null)}>
          Choose what happens to “{shown(clash.name)}”…
        </button>
      )}
    </div>
  );
}

const Bar = ({ part }: { part: number }) => (
  <span className="prog" role="progressbar" aria-valuenow={Math.round(part * 100)} aria-valuemin={0} aria-valuemax={100} aria-label="Progress">
    <i style={{ transform: `scaleX(${Math.min(1, part)})` }} />
  </span>
);

function jobClash(pc: PcId, j: Job, tell: (e: unknown) => void): Clash[] {
  if (j.status.is !== "asking") return [];
  return [
    {
      id: `job ${j.id}`,
      name: j.status.name,
      to: j.to ?? "",
      folder: j.status.folder,
      onlyBeside: j.status.only_beside,
      more: j.items > 1,
      answer: (clash, all) => void ask(pc, { do: "answer", job: j.id, clash, all }, "done").catch(tell),
    },
  ];
}
function uploadClash(u: Upload, all: Upload[]): Clash[] {
  if (u.state !== "asking") return [];
  return [
    {
      id: `upload ${u.key}`,
      name: nameOf(u.file.name),
      to: u.folder,
      folder: false,
      onlyBeside: false,
      more: all.filter(isActive).length > 1,
      answer: (clash, every) => answerUpload(u.key, clash, every),
    },
  ];
}
