// DeskRoost as an app of the phone or PC, under a name of one's own: useful with more than one address.

import { useState } from "react";
import { getState } from "./state";
import { Dialog, DialogHead, focusFirst } from "./ui";

const KEPT = "deskroost-app-name";
const MOST = 30;
/** What the browser hands over when the page can be installed. */
interface Offer extends Event {
  prompt(): Promise<unknown>;
}
let offer: Offer | null = null;
let arrived: (() => void) | null = null;

const kept = () => {
  try {
    return localStorage.getItem(KEPT) ?? "";
  } catch {
    return "";
  }
};
/** The browser takes the name from this file, so the hub writes it in there. */
function use(name: string) {
  const link = document.querySelector<HTMLLinkElement>("link[rel=manifest]");
  const to = name ? `/manifest.webmanifest?${new URLSearchParams({ name })}` : "/manifest.webmanifest";
  if (!link || link.getAttribute("href") === to) return;
  // An offer from before has the old name.
  offer = null;
  link.setAttribute("href", to);
}
/** Before the browser looks, so call it at the start. */
export function prepareInstall() {
  addEventListener("beforeinstallprompt", (e) => {
    e.preventDefault();
    offer = e as Offer;
    arrived?.();
  });
  use(kept());
}
const isApp = () => matchMedia("(display-mode: standalone)").matches;
const offered = () =>
  new Promise<Offer | null>((done) => {
    if (offer) return done(offer);
    const timer = setTimeout(() => done(null), 3000);
    arrived = () => {
      clearTimeout(timer);
      arrived = null;
      done(offer);
    };
  });

export function Install({ onClose }: { onClose(): void }) {
  const [name, setName] = useState(() => {
    const s = getState();
    const pc = s.pcs.find((p) => p.id === s.pc)?.name ?? "DeskRoost";
    return kept() || pc.charAt(0).toUpperCase() + pc.slice(1);
  });
  const [step, setStep] = useState<"name" | "waits" | "byHand">("name");
  const app = isApp();
  const go = async () => {
    const chosen = name.trim();
    try {
      localStorage.setItem(KEPT, chosen);
    } catch {
      // Private mode. The name holds until the page closes.
    }
    use(chosen);
    setStep("waits");
    const now = await offered();
    offer = null;
    if (!now) return setStep("byHand");
    try {
      await now.prompt();
      onClose();
    } catch {
      setStep("byHand");
    }
  };
  return (
    <Dialog label="Install as an app" onClose={onClose}>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void go();
        }}
      >
        <DialogHead title="Install as an app" onClose={onClose} />
        <div className="db">
          {app ? (
            <p>This is the installed app. To give it another name, remove it from this device, open {location.host} in the browser and choose “Install as an app” there.</p>
          ) : step === "byHand" ? (
            <>
              <p role="status">
                The name is set to <b>{name.trim()}</b>. Now open the menu ⋮ of the browser and choose <b>Add to Home screen</b> or <b>Install app</b>.
              </p>
              <p className="mut">Is it installed already? Remove that app first, or it keeps its old name.</p>
            </>
          ) : (
            <label className="appname">
              <span>Name of the app</span>
              <input className="inp" value={name} maxLength={MOST} required ref={focusFirst} autoComplete="off" onChange={(e) => setName(e.target.value)} />
            </label>
          )}
        </div>
        <div className="df">
          <button type="button" className="btn" onClick={onClose}>
            {app || step === "byHand" ? "Close" : "Cancel"}
          </button>
          {!app && step !== "byHand" && (
            <button className="btn pri" disabled={step === "waits" || !name.trim()}>
              {step === "waits" ? "One moment…" : "Install"}
            </button>
          )}
        </div>
      </form>
    </Dialog>
  );
}

/** An installed app has no button of the browser for it. */
export function reloadPage() {
  const unsent = document.querySelector<HTMLTextAreaElement>(".tbox textarea")?.value.trim();
  if (unsent && !confirm("The message you are writing is not sent and will be lost. Reload anyway?")) return;
  location.reload();
}
