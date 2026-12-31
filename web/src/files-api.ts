// Requests about files, downloads, and uploads that go on while another screen is open.

import { fileAddress, folderAddress } from "./address";
import type { Answers, Folder, OnClash, Req } from "./files";
import { RequestFailed } from "./hub";
import type { ApiError, PcId } from "./proto";
import { hub } from "./state";
import { toast } from "./ui";

/** The hub refuses longer WebSocket messages. */
const LONGEST_MESSAGE = 60_000;

/** The answer of kind `is`, or `null` when the PC gave the other one it may give. */
export async function ask<K extends keyof Answers>(pc: PcId, req: Req, is: K): Promise<Answers[K] | null> {
  const long = new Blob([JSON.stringify(req)]).size > LONGEST_MESSAGE;
  const reply = long
    ? await post<{ is: string; data?: unknown }>("/api/files/request", JSON.stringify({ pc, req }))
    : await hub.request(pc, { op: "files", ...req });
  return reply.is === is ? ((reply as { data?: unknown }).data as Answers[K]) : null;
}

async function post<T>(url: string, body: BodyInit, signal?: AbortSignal): Promise<T> {
  let r: Response;
  try {
    r = await fetch(url, { method: "POST", body, headers: { "content-type": typeof body === "string" ? "application/json" : "application/octet-stream" }, signal: signal ?? null });
  } catch (e) {
    if (signal?.aborted) throw e;
    throw new RequestFailed({ code: "offline" });
  }
  if (r.ok) return (await r.json()) as T;
  const error = (await r.json().catch(() => null)) as Partial<ApiError> | null;
  if (error?.code) throw new RequestFailed(error as ApiError);
  throw new RequestFailed({ code: r.status >= 500 || r.status === 408 ? "unavailable" : "bad_request", message: r.status === 401 ? "log in again" : `the hub refused it (${r.status})` });
}

export function reason(e: unknown): string {
  if (!(e instanceof RequestFailed)) return e instanceof Error ? e.message : "something went wrong";
  if (e.error.code === "offline") return "this PC cannot be reached";
  return e.error.message ?? "something went wrong on the PC";
}
/** For the start of a line. */
export const sentence = (e: unknown) => {
  const text = reason(e);
  return text.charAt(0).toUpperCase() + text.slice(1);
};

/** The whole folder. A large one comes in pages. */
export async function listAll(pc: PcId, folder: string | null, progress: (n: number, of: number) => void, wanted: () => boolean): Promise<Folder | null> {
  const first = await ask(pc, { do: "list", folder }, "folder");
  if (!first) return null;
  const entries = first.entries;
  while (entries.length < first.total) {
    if (!wanted()) return null;
    progress(entries.length, first.total);
    const more = await ask(pc, { do: "more", id: first.id, from: entries.length }, "more");
    if (!more?.length) break;
    for (const e of more) entries.push(e);
  }
  return first;
}

export async function download(pc: PcId, paths: string[]) {
  for (const [i, path] of paths.entries()) {
    const { url } = await post<{ url: string }>("/api/files/download", JSON.stringify({ pc, path }));
    const a = document.createElement("a");
    a.href = url;
    a.download = "";
    a.click();
    // Browsers drop downloads that start in the same moment.
    if (i < paths.length - 1) await sleep(400);
  }
}

/** Whoever opens it must log in to this hub. */
export async function copyText(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    toast("The browser did not allow copying", "err");
    return false;
  }
}
export function copyLink(pcName: string, path: string, folder = false) {
  navigator.clipboard.writeText(`${location.origin}/${(folder ? folderAddress : fileAddress)(pcName, path)}`).then(
    () => toast("Link copied. It opens after login."),
    () => toast("The browser did not allow copying", "err"),
  );
}

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

// ------------------------------------------------------------ uploads

export interface Upload {
  key: number;
  pc: PcId;
  folder: string;
  file: File;
  sent: number;
  state: "waiting" | "sending" | "asking" | "done" | "failed" | "stopped";
  error: string | null;
}

const AT_ONCE = 2;
/** Grows while pieces arrive quickly. The hub accepts up to 2 MB and waits 30 s for one. */
const SMALLEST = 128 * 1024;
const LARGEST = 2 * 1024 * 1024;
const PATIENCE = 2 * 60_000;

let uploads: Upload[] = [];
let nextKey = 1;
const listeners = new Set<() => void>();
const stops = new Map<number, AbortController>();
const answers = new Map<number, (clash: OnClash) => void>();
/** For every later clash, until all uploads have ended. */
let always: OnClash | null = null;

export const getUploads = () => uploads;
export function onUploads(l: () => void) {
  listeners.add(l);
  return () => void listeners.delete(l);
}
function put(all: Upload[]) {
  uploads = all;
  for (const l of listeners) l();
}
const change = (key: number, by: Partial<Upload>) => put(uploads.map((u) => (u.key === key ? { ...u, ...by } : u)));
export const isActive = (u: Upload) => u.state === "waiting" || u.state === "sending" || u.state === "asking";

export function upload(pc: PcId, folder: string, files: File[]) {
  // What ended before is old news now.
  const kept = uploads.some(isActive) ? uploads : [];
  put([...kept, ...files.map((file): Upload => ({ key: nextKey++, pc, folder, file, sent: 0, state: "waiting", error: null }))]);
  next();
}
/** The files that were let go here. Folders among them are left out, and the user is told. */
export function filesDropped(data: DataTransfer): File[] {
  const dropped = [...data.items].filter((i) => i.kind === "file");
  const isFolder = (i: DataTransferItem) => !!i.webkitGetAsEntry()?.isDirectory;
  if (dropped.some(isFolder)) toast("Folders cannot be uploaded yet. Drop the files in them instead.", "err");
  return dropped.filter((i) => !isFolder(i)).flatMap((i) => i.getAsFile() ?? []);
}
export function stopUpload(key: number) {
  change(key, { state: "stopped" });
  answers.get(key)?.("skip");
  stops.get(key)?.abort();
  next();
}
export function stopAll() {
  for (const u of uploads) if (isActive(u)) stopUpload(u.key);
}
export function answerUpload(key: number, clash: OnClash, all: boolean) {
  if (all) always = clash;
  for (const [k, answer] of answers) if (all || k === key) answer(clash);
}
export const clearUploads = () => put(uploads.filter(isActive));

function next() {
  if (!uploads.some(isActive)) {
    always = null;
    removeEventListener("beforeunload", warn);
    return;
  }
  addEventListener("beforeunload", warn);
  while (stops.size < AT_ONCE) {
    const u = uploads.find((x) => x.state === "waiting" && !stops.has(x.key));
    if (!u) return;
    const stop = new AbortController();
    stops.set(u.key, stop);
    void send(u, stop.signal)
      .then(
        (done) => stop.signal.aborted || change(u.key, { state: done ? "done" : "stopped", sent: done ? u.file.size : 0 }),
        (e: unknown) => stop.signal.aborted || change(u.key, { state: "failed", error: reason(e) }),
      )
      .finally(() => {
        stops.delete(u.key);
        next();
      });
  }
}
const warn = (e: BeforeUnloadEvent) => e.preventDefault();

async function choice(key: number): Promise<OnClash> {
  if (always) return always;
  change(key, { state: "asking" });
  const clash = await new Promise<OnClash>((r) => answers.set(key, r));
  answers.delete(key);
  return clash;
}

/** Again while the PC is busy or away for a moment. Only for steps that may run twice. */
async function patiently<T>(signal: AbortSignal, step: () => Promise<T>): Promise<T> {
  const end = Date.now() + PATIENCE;
  for (let wait = 300; ; wait = Math.min(wait * 2, 5_000)) {
    try {
      return await step();
    } catch (e) {
      const passing = e instanceof RequestFailed && (e.error.code === "offline" || e.error.code === "unavailable");
      if (!passing || signal.aborted || Date.now() > end) throw e;
      await sleep(wait);
      signal.throwIfAborted();
    }
  }
}

/** False when the user skipped it. */
async function send(u: Upload, signal: AbortSignal): Promise<boolean> {
  const { pc, folder, file } = u;
  const start = () => ask(pc, { do: "upload", folder, name: file.name, size: file.size }, "upload");
  change(u.key, { state: "sending" });
  let begun = await start();
  let clash: OnClash = "ask";
  try {
    if (begun?.exists) {
      // The PC gives up on an upload that stands still, and a person may take long to answer.
      await ask(pc, { do: "stop_upload", id: begun.id }, "done");
      begun = null;
      clash = await choice(u.key);
      if (clash === "skip" || signal.aborted) return false;
      change(u.key, { state: "sending" });
      begun = await start();
    }
    if (!begun) throw new Error("the PC gave an unexpected answer");
    const { id } = begun;
    signal.throwIfAborted();
    let piece = SMALLEST;
    for (let at = 0; at < file.size; ) {
      const part = await file
        .slice(at, at + piece)
        .arrayBuffer()
        .catch(() => {
          throw new Error("the file on this device was changed or removed");
        });
      const from = at;
      const began = Date.now();
      at = await patiently(signal, () => post<number>(`/api/files/upload/${encodeURIComponent(pc)}/${id}/${from}`, part, signal));
      const took = Date.now() - began;
      if (took < 1_000) piece = Math.min(piece * 2, LARGEST);
      else if (took > 6_000) piece = Math.max(piece / 2, SMALLEST);
      change(u.key, { sent: at });
    }
    for (;;) {
      const path = await patiently(signal, () => ask(pc, { do: "finish", id, clash }, "path"));
      if (path !== null) {
        begun = null;
        return true;
      }
      // Something took the name while the file was on its way.
      clash = await choice(u.key);
      if (clash === "skip" || signal.aborted) return false;
      change(u.key, { state: "sending" });
    }
  } finally {
    if (begun) void ask(pc, { do: "stop_upload", id: begun.id }, "done").catch(() => {});
  }
}

/** One small file without a row in the list of uploads. Its path on the PC. */
export async function putFile(pc: PcId, folder: string, name: string, file: Blob, signal: AbortSignal): Promise<string> {
  const begun = await patiently(signal, () => ask(pc, { do: "upload", folder, name, size: file.size }, "upload"));
  if (!begun) throw new Error("the PC gave an unexpected answer");
  const { id } = begun;
  try {
    for (let at = 0; at < file.size; ) {
      const part = await file.slice(at, at + LARGEST / 4).arrayBuffer();
      const from = at;
      at = await patiently(signal, () => post<number>(`/api/files/upload/${encodeURIComponent(pc)}/${id}/${from}`, part, signal));
    }
    const path = await patiently(signal, () => ask(pc, { do: "finish", id, clash: "ask" }, "path"));
    if (path === null) throw new Error("a file with this name exists");
    return path;
  } catch (e) {
    void ask(pc, { do: "stop_upload", id }, "done").catch(() => {});
    throw e;
  }
}
