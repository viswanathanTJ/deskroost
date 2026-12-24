// The desktop of a PC: the video that comes and the input that goes. See crates/screen.

export interface RemoteScreen {
  id: string;
  name: string;
  width: number;
  height: number;
  primary: boolean;
}
export interface About {
  codec: string;
  encoder: string;
  screen: string;
  screens: RemoteScreen[];
}
export type Quality = "sharp" | "normal" | "light";
export type Say =
  | { t: "move"; x: number; y: number }
  | { t: "button"; button: number; down: boolean }
  | { t: "wheel"; x: number; y: number }
  | { t: "key"; code: number; down: boolean }
  | { t: "text"; text: string }
  | { t: "clip"; text: string }
  | { t: "seen"; n: number }
  | { t: "quality"; to: Quality };

export const DELTA = 0;
export const KEY = 1;
/** A text the PC copied; first in a snapshot it is an `About`. */
export const TEXT = 2;
export interface Part {
  kind: number;
  body: Uint8Array;
}

/** Output arrives cut and joined at any place. */
export class Parts {
  private rest: Uint8Array = new Uint8Array(0);

  clear() {
    this.rest = new Uint8Array(0);
  }
  push(data: Uint8Array): Part[] {
    const all = new Uint8Array(this.rest.length + data.length);
    all.set(this.rest);
    all.set(data, this.rest.length);
    const view = new DataView(all.buffer);
    const out: Part[] = [];
    let at = 0;
    while (all.length - at >= 5) {
      const end = at + 5 + view.getUint32(at);
      if (end > all.length) break;
      out.push({ kind: view.getUint8(at + 4), body: all.subarray(at + 5, end) });
      at = end;
    }
    this.rest = all.slice(at);
    return out;
  }
}

/** Past this the decoder is behind, so the PC is not told yet that it may send more. */
const MAX_DECODING = 4;

export class Player {
  private readonly parts = new Parts();
  private decoder: VideoDecoder | null = null;
  private codec = "";
  private seen = 0;
  private told = 0;
  private time = 0;

  constructor(
    private readonly canvas: HTMLCanvasElement,
    private readonly on: {
      about(about: About): void;
      seen(n: number): void;
      copied(text: string): void;
      /** Only a new snapshot helps. */
      broken(why: string): void;
    },
  ) {}

  snapshot(data: Uint8Array) {
    this.parts.clear();
    this.seen = this.told = 0;
    const [first, ...pictures] = this.parts.push(data);
    if (!first) return;
    const about = JSON.parse(new TextDecoder().decode(first.body)) as About;
    this.start(about.codec);
    this.on.about(about);
    for (const p of pictures) this.decode(p);
  }

  output(data: Uint8Array) {
    for (const p of this.parts.push(data)) {
      if (p.kind === TEXT) this.on.copied(new TextDecoder().decode(p.body));
      else {
        this.seen++;
        this.decode(p);
      }
    }
    this.tell();
  }

  close() {
    if (this.decoder && this.decoder.state !== "closed") this.decoder.close();
    this.decoder = null;
  }

  private start(codec: string) {
    if (this.decoder?.state === "configured" && codec === this.codec) {
      this.decoder.reset();
    } else {
      this.close();
      const paint = this.canvas.getContext("2d", { alpha: false, desynchronized: true });
      const decoder = new VideoDecoder({
        output: (frame) => {
          const { displayWidth: w, displayHeight: h } = frame;
          if (this.canvas.width !== w || this.canvas.height !== h) {
            this.canvas.width = w;
            this.canvas.height = h;
          }
          paint?.drawImage(frame, 0, 0);
          frame.close();
          this.tell();
        },
        error: (e) => {
          if (this.decoder !== decoder) return;
          this.decoder = null;
          this.on.broken(e.message);
        },
      });
      this.decoder = decoder;
      this.codec = codec;
    }
    this.decoder?.configure({ codec, optimizeForLatency: true });
  }

  private decode(p: Part) {
    if (this.decoder?.state !== "configured") return;
    this.decoder.decode(
      new EncodedVideoChunk({ type: p.kind === KEY ? "key" : "delta", timestamp: (this.time += 16_667), data: p.body }),
    );
  }

  private tell() {
    if (this.told === this.seen || (this.decoder?.decodeQueueSize ?? 0) > MAX_DECODING) return;
    this.told = this.seen;
    this.on.seen(this.seen);
  }
}

/** What to do to a program's text so that it follows a text field: how many to erase, then what to type. */
export function typed(before: string, now: string): { erase: number; text: string } {
  const [a, b] = [Array.from(before), Array.from(now)];
  let same = 0;
  while (same < a.length && same < b.length && a[same] === b[same]) same++;
  return { erase: a.length - same, text: b.slice(same).join("") };
}

/** Browser key places to Linux key codes. */
const row = (from: number, names: string) => names.split(" ").map((n, i) => [n, from + i] as const);
export const KEYS: ReadonlyMap<string, number> = new Map([
  ...row(1, "Escape Digit1 Digit2 Digit3 Digit4 Digit5 Digit6 Digit7 Digit8 Digit9 Digit0 Minus Equal Backspace Tab"),
  ...row(16, "KeyQ KeyW KeyE KeyR KeyT KeyY KeyU KeyI KeyO KeyP BracketLeft BracketRight Enter ControlLeft"),
  ...row(30, "KeyA KeyS KeyD KeyF KeyG KeyH KeyJ KeyK KeyL Semicolon Quote Backquote ShiftLeft Backslash"),
  ...row(44, "KeyZ KeyX KeyC KeyV KeyB KeyN KeyM Comma Period Slash ShiftRight NumpadMultiply AltLeft Space CapsLock"),
  ...row(59, "F1 F2 F3 F4 F5 F6 F7 F8 F9 F10 NumLock ScrollLock"),
  ...row(71, "Numpad7 Numpad8 Numpad9 NumpadSubtract Numpad4 Numpad5 Numpad6 NumpadAdd Numpad1 Numpad2 Numpad3 Numpad0 NumpadDecimal"),
  ...row(86, "IntlBackslash F11 F12 IntlRo"),
  ...row(96, "NumpadEnter ControlRight NumpadDivide PrintScreen AltRight"),
  ...row(102, "Home ArrowUp PageUp ArrowLeft ArrowRight End ArrowDown PageDown Insert Delete"),
  ...row(113, "AudioVolumeMute AudioVolumeDown AudioVolumeUp"),
  ["NumpadEqual", 117],
  ["Pause", 119],
  ["IntlYen", 124],
  ["MetaLeft", 125],
  ["MetaRight", 126],
  ["ContextMenu", 127],
]);
export const code = (name: string) => KEYS.get(name) ?? 0;
