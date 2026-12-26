// One file in the whole window. It has an address of its own, so it can be bookmarked and sent.

import { copyBox } from "../../CopyBox";
import { useLoad } from "../again";
import { Painted } from "../Painted";
import { type ReactNode, useEffect, useState } from "react";
import { rawAddress } from "../../address";
import { nameOf, parentOf, shown } from "../../files";
import { copyLink, download, sentence } from "../../files-api";
import { inTab, newTab } from "../../new-tab";
import { locate, tabAddress } from "../../open-path";
import { closeFile, openFile, useApp, useCurrentPc } from "../../state";
import { bytes, Dialog, Icon, Segments, toast } from "../../ui";
import { Markdown } from "./Markdown";
import { Picture } from "./Picture";
import { kindOf, resolve } from "./preview";

/** Longer texts are cut, so that a huge log does not stop the browser. */
const MOST_TEXT = 1 << 20;

type Loaded = { is: "loading" } | { is: "problem"; text: string } | { is: "data"; size: number } | { is: "ready"; size: number; text: string | null };

export function FileView({ path }: { path: string }) {
  const pc = useCurrentPc();
  const around = useApp((s) => s.around);
  const [source, setSource] = useState(false);
  const [again, setAgain] = useState(0);
  const kind = kindOf(path);
  const id = pc?.id ?? "";
  const raw = rawAddress(id, path);
  const name = shown(nameOf(path));

  useEffect(() => setSource(false), [path]);
  const at = around.indexOf(path);
  const step = (by: number) => {
    const next = around[at + by];
    if (at >= 0 && next) openFile(next, around);
  };
  const get = () => void download(id, [path]).catch((e: unknown) => toast(sentence(e), "err"));

  return (
    <Dialog label={name} className="fview" onClose={closeFile}>
      <div
        className="fvhead"
        onKeyDown={(e) => {
          if (e.key === "ArrowLeft") step(-1);
          else if (e.key === "ArrowRight") step(1);
        }}
      >
        <button className="btn ghost icon" aria-label="Close" title="Close (Esc)" onClick={closeFile}>
          <Icon name="back" />
        </button>
        <span className="fvname">
          <b className="ell">
            <bdi>{name}</bdi>
          </b>
          <small className="ell mut">
            {pc?.name} · {shown(parentOf(path))}
          </small>
        </span>
        {(kind === "markdown" || kind === "page") && (
          <Segments<"page" | "source">
            label="Show as"
            value={source ? "source" : "page"}
            options={[
              ["page", "Page"],
              ["source", "Source"],
            ]}
            onChange={(v) => setSource(v === "source")}
          />
        )}
        {at >= 0 && around.length > 1 && (
          <span className="row only-d">
            <button className="btn ghost icon" aria-label="Previous file" title="Previous file (←)" disabled={at === 0} onClick={() => step(-1)}>
              <Icon name="chevr" className="flip" />
            </button>
            <button className="btn ghost icon" aria-label="Next file" title="Next file (→)" disabled={at === around.length - 1} onClick={() => step(1)}>
              <Icon name="chevr" />
            </button>
          </span>
        )}
        <button className="btn ghost icon only-d" aria-label="Load again" title="Load again" onClick={() => setAgain((n) => n + 1)}>
          <Icon name="refresh" />
        </button>
        <button className="btn ghost icon" aria-label="Show in its folder" title="Show in its folder" onClick={() => locate(id, null, path)}>
          <Icon name="locate" />
        </button>
        <button className="btn ghost icon" aria-label="Copy link" title="Copy link" onClick={() => copyLink(pc?.name ?? "", path)}>
          <Icon name="link" />
        </button>
        <button className="btn ghost icon" aria-label="Download" title="Download" onClick={get}>
          <Icon name="down" />
        </button>
        <a className="btn ghost icon" aria-label="Open only the file in a new tab" title="Only the file, in a new tab" href={raw} target="_blank" rel="noopener" onClick={inTab}>
          <Icon name="newtab" />
        </a>
      </div>
      <div className="fvbody">
        {!pc ? <p className="empty">Connecting…</p> : <FileBody pc={id} path={path} source={source} again={again} open={(p) => openFile(p)} />}
      </div>
    </Dialog>
  );
}

/** The file itself. `again` counts up to read it anew: what is shown stays until then. */
export function FileBody({ pc, path, source, again, open }: { pc: string; path: string; source: boolean; again: number; open(path: string): void }) {
  const online = useApp((s) => !!s.pcs.find((p) => p.id === pc)?.online);
  const pcName = useApp((s) => s.pcs.find((p) => p.id === pc)?.name ?? "The PC");
  const [file, setFile] = useState<Loaded>({ is: "loading" });
  const kind = kindOf(path);
  const asText = kind === "text" || kind === "markdown" || (kind === "page" && source);
  const raw = rawAddress(pc, path);
  const name = shown(nameOf(path));
  const load = async (stop: AbortSignal) => {
    if (!online) return;
    try {
      const now = await look(raw, asText, stop);
      setFile((was) => (was.is === "ready" && now.is === "ready" && was.text === now.text && was.size === now.size ? was : now));
    } catch (e) {
      if (!stop.aborted) setFile({ is: "problem", text: sentence(e) });
    }
  };
  // Another file, not the same one again.
  const of = `${raw} ${asText}`;
  const [shownOf, setShownOf] = useState(of);
  if (shownOf !== of) {
    setShownOf(of);
    setFile({ is: "loading" });
  }
  useLoad(load, [online, raw, asText], again);
  const get = () => void download(pc, [path]).catch((e: unknown) => toast(sentence(e), "err"));
  let body: ReactNode;
  if (!online) body = <p className="empty">{pcName} is offline. The file appears when it is back.</p>;
  else if (file.is === "loading") body = <p className="empty" role="status">Loading…</p>;
  else if (file.is === "problem") body = <p className="empty">{file.text}</p>;
  else if (file.is === "data")
    body = (
      <div className="empty">
        <p>This kind of file has no preview.</p>
        <button className="btn pri" onClick={get}>
          <Icon name="down" /> Download {bytes(file.size)}
        </button>
      </div>
    );
  else if (file.text !== null) {
    const text = file.text;
    body = (
      <div className="fvtext" tabIndex={0} key={path}>
        {file.size > MOST_TEXT && <p className="brbar c-amber">Only the first {bytes(MOST_TEXT)} of {bytes(file.size)} are shown.</p>}
        {kind === "markdown" && !source ? (
          <Markdown
            text={text}
            links={{
              // Pictures from other sites would tell them that you read this.
              picture: (src) => (/^([a-z][a-z0-9+.-]*:|\/\/)/i.test(src) ? null : rawAddress(pc, resolve(parentOf(path), src))),
              box: copyBox,
              address: (href) => (href.startsWith("#") ? href : tabAddress(pc, resolve(parentOf(path), href))),
              open: (href, tab) => {
                const to = resolve(parentOf(path), href);
                if (!href.startsWith("#")) return tab && newTab(tabAddress(pc, to)) ? undefined : open(to);
                document.getElementById(`md-${decode(href.slice(1)).toLowerCase()}`)?.scrollIntoView();
              },
            }}
          />
        ) : text ? (
          <pre className="fvsource">
            <Painted path={path} text={text} />
          </pre>
        ) : (
          <p className="empty">This file is empty.</p>
        )}
      </div>
    );
  } else body = <Media key={`${raw} ${again}`} kind={kind} raw={raw} name={name} failed={() => setFile({ is: "problem", text: "The browser cannot show this file. Download it instead." })} />;

  return body;
}

function Media({ kind, raw, name, failed }: { kind: string; raw: string; name: string; failed(): void }) {
  // The hub also locks the page in, however it is opened. See `Trust::Page` in the files crate.
  if (kind === "page") return <iframe title={name} src={raw} sandbox="allow-scripts allow-forms allow-modals allow-downloads allow-popups allow-popups-to-escape-sandbox" />;
  if (kind === "image") return <Picture src={raw} name={name} failed={failed} />;
  if (kind === "video") return <video src={raw} controls autoPlay playsInline onError={failed} />;
  if (kind === "audio") return <audio src={raw} controls autoPlay onError={failed} />;
  if (navigator.pdfViewerEnabled) return <iframe title={name} src={raw} />;
  return (
    <div className="empty">
      <p>This browser shows PDFs only in an app of their own.</p>
      <a className="btn pri" href={raw} target="_blank" rel="noopener" onClick={inTab}>
        Open the PDF
      </a>
    </div>
  );
}

const decode = (s: string) => {
  try {
    return decodeURIComponent(s);
  } catch {
    return s;
  }
};

/** Asks for the text, or only whether the file can be read. */
async function look(raw: string, asText: boolean, signal: AbortSignal): Promise<Loaded> {
  const r = await fetch(raw, { signal, headers: { range: `bytes=0-${asText ? MOST_TEXT - 1 : 0}` } });
  if (!r.ok) {
    const error = (await r.json().catch(() => null)) as { message?: string } | null;
    throw new Error(error?.message ?? (r.status === 401 ? "log in again" : "this PC cannot be reached"));
  }
  const size = Number(r.headers.get("content-range")?.split("/")[1] ?? r.headers.get("content-length") ?? 0);
  if (asText && r.headers.get("content-type") === "application/octet-stream") return { is: "data", size };
  return { is: "ready", size, text: asText ? await r.text() : null };
}
