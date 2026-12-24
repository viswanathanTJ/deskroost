// A label on everything that can be pressed. Typing the label presses it.

export const PRESSABLE = [
  "a[href]",
  "button",
  "input",
  "select",
  "textarea",
  "summary",
  "[role=button]",
  "[role=tab]",
  "[role=option]",
  "[role=menuitem]",
  "[role=treeitem]",
  "[tabindex]:not([tabindex='-1'])",
  ".pane .xt",
].join();

/** Easy to reach first. */
const FIRST = "FJKGHLDSAEIOWRUVNMCTPBXYZQ";
const SECOND = "FJDKSLAGHEIRUWOCMNPTVBXYZQ";

/**
 * A label for everything in every area, given how many each has. As many as possible get one letter. What is left
 * over gets two, the largest areas first, and an area has a first letter of its own. No label is the beginning of
 * another or of a letter in `taken`.
 */
export function labels(areas: number[], taken: ReadonlySet<string>): string[][] {
  const free = [...FIRST].filter((c) => !taken.has(c));
  const out = areas.map((): string[] => []);
  const bySize = areas.map((n, i) => ({ n, i })).sort((a, b) => b.n - a.n || a.i - b.i);
  // How many areas have to share out two letters until the others fit.
  let single = areas.reduce((sum, n) => sum + n, 0);
  let firsts = 0;
  const long: typeof bySize = [];
  for (const area of bySize) {
    if (single <= free.length - firsts) break;
    long.push(area);
    single -= area.n;
    firsts += Math.ceil(area.n / SECOND.length);
  }
  const spare = [...free];
  const ends = spare.splice(Math.max(0, spare.length - firsts));
  areas.forEach((n, i) => {
    if (!long.some((l) => l.i === i)) out[i] = spare.splice(0, n);
  });
  for (const { n, i } of long) {
    // Letters that nobody needs go to the first of its rows.
    const label = out[i] ?? [];
    label.push(...spare.splice(0, n));
    while (label.length < n && ends.length) {
      const first = ends.shift();
      label.push(...[...SECOND].slice(0, n - label.length).map((c) => `${first}${c}`));
    }
  }
  // Too few letters for one of its own in every area: they share them, in the order on the screen.
  if (out.some((l, i) => l.length < (areas[i] ?? 0))) {
    const pairs = free.flatMap((a) => [...SECOND].map((b) => a + b));
    return areas.map((n) => pairs.splice(0, n));
  }
  return out;
}

/** What belongs together on the screen. */
const AREAS = "[role=tablist],[role=listbox],.tbox,.tside section,.tlrows,#flist,.fhead,.dkside,.dkmain,.list,.panel,nav,header,footer,section,aside,dialog,#main";

interface Hint {
  label: string;
  el: HTMLElement;
  mark: HTMLElement;
}
let shown: { box: HTMLElement; hints: Hint[]; typed: string; timer: number } | null = null;
export const hintsOpen = () => !!shown;

function visible(el: HTMLElement): DOMRect | null {
  const r = el.getBoundingClientRect();
  const left = Math.max(r.left, 0);
  const top = Math.max(r.top, 0);
  const right = Math.min(r.right, innerWidth);
  const bottom = Math.min(r.bottom, innerHeight);
  if (right - left < 4 || bottom - top < 4 || !el.checkVisibility({ visibilityProperty: true, opacityProperty: true })) return null;
  // Something on top of it, or scrolled out of its list.
  const seen = [
    [(left + right) / 2, (top + bottom) / 2],
    [left + 3, top + 3],
    [right - 3, bottom - 3],
  ].some(([x = 0, y = 0]) => {
    const at = document.elementFromPoint(x, y);
    return at && (el.contains(at) || (at instanceof HTMLLabelElement && at.control === el));
  });
  return seen ? r : null;
}

function targets(): HTMLElement[] {
  const root = [...document.querySelectorAll("dialog[open]")].at(-1) ?? document;
  return [...root.querySelectorAll<HTMLElement>(PRESSABLE)].filter(
    (el) => !el.matches(":disabled,[aria-disabled=true],[type=hidden],.xterm-helper-textarea,.xterm *") && visible(el),
  );
}

function place(h: Hint): boolean {
  const r = h.el.isConnected ? visible(h.el) : null;
  h.mark.hidden = !r || !h.label.startsWith(shown?.typed ?? "");
  if (r) {
    h.mark.style.left = `${Math.min(innerWidth - 30, Math.max(2, r.left - 4))}px`;
    h.mark.style.top = `${Math.min(innerHeight - 22, Math.max(2, r.top - 4))}px`;
  }
  return !!r;
}
const placeAll = () => shown?.hints.forEach(place);

/** Where the keyboard was before the labels took it. */
let left: HTMLElement | null = null;
export const hintsFrom = () => (left?.isConnected ? left : null);

/** After the prefix: what has a key of its own shows that one, and `taken` are the letters no other label may begin with. */
export interface Keys {
  of: ReadonlyMap<string, string>;
  taken: ReadonlySet<string>;
}
export function openHints(keys?: Keys) {
  closeHints();
  const at = document.activeElement;
  left = null;
  if (at instanceof HTMLElement && typing(at)) {
    left = at;
    // At once, so that the browser's own keys such as Ctrl+L work from here on.
    at.blur();
  }
  const found = targets();
  if (!found.length) return;
  const fixed = new Map(
    found.flatMap((el) => {
      const own = keys?.of.get(el.dataset.does ?? "");
      const key = own ?? (el.dataset.key && (/\d/.test(el.dataset.key) || !keys?.taken.has(el.dataset.key)) ? el.dataset.key : undefined);
      return key ? [[el, own && /[A-Z]/.test(own) ? `⇧${own}` : key.toUpperCase()] as const] : [];
    }),
  );
  const areas = new Map<Element | null, HTMLElement[]>();
  for (const el of found) {
    if (fixed.has(el)) continue;
    const area = el.closest(AREAS);
    areas.set(area, [...(areas.get(area) ?? []), el]);
  }
  const groups = [...areas.values()];
  const given = labels(
    groups.map((g) => g.length),
    new Set([...fixed.values(), ...(keys?.taken ?? [])]),
  );
  const others = new Map(groups.flatMap((g, i) => g.map((el, n) => [el, given[i]?.[n]] as const)));
  const box = document.createElement("div");
  box.id = "hints";
  box.popover = "manual";
  const hints = found.flatMap((el): Hint[] => {
    const label = fixed.get(el) ?? others.get(el);
    if (!label) return [];
    const mark = document.createElement("kbd");
    mark.append(...[...label].map((c) => Object.assign(document.createElement("span"), { textContent: c })));
    return [{ label, el, mark }];
  });
  const help = document.createElement("div");
  help.id = "gohint";
  help.setAttribute("role", "status");
  help.innerHTML = left?.isConnected
    ? "<b>Type a label</b> <kbd>Esc</kbd> close the same key: back to typing"
    : "<b>Type a label</b> <kbd>Esc</kbd> close";
  // After the prefix the list of keys says it.
  box.append(...hints.map((h) => h.mark), ...(keys ? [] : [help]));
  document.body.append(box);
  // Above open dialogs, too.
  box.showPopover();
  // Lists change while the labels are shown, and a label must stay with its row.
  shown = { box, hints, typed: "", timer: window.setInterval(placeAll, 150) };
  placeAll();
  addEventListener("pointerdown", closeHints, true);
  addEventListener("scroll", placeAll, true);
  addEventListener("blur", closeHints);
}

export function closeHints() {
  if (!shown) return;
  clearInterval(shown.timer);
  shown.box.remove();
  shown = null;
  removeEventListener("pointerdown", closeHints, true);
  removeEventListener("scroll", placeAll, true);
  removeEventListener("blur", closeHints);
}

/** Whether keys pressed there are text. */
const typing = (el: EventTarget | null) =>
  el instanceof HTMLElement &&
  (el.isContentEditable || el.matches("textarea,select,input:not([type=checkbox],[type=radio],[type=button],[type=submit],[type=range])"));

/** The shortcut that works everywhere: leaves the terminal or text field and shows the labels. Again: back to it. */
export function toggleHints() {
  if (!shown) return openHints();
  closeHints();
  if (left?.isConnected) left.focus();
}

/** The first letter of a longer label was typed. */
export const hintBegun = () => !!shown?.typed;
/** A key while the labels are shown. False: no label begins like this. */
export function hintKey(e: KeyboardEvent): boolean {
  if (!shown || ["Shift", "CapsLock", "Control", "Alt", "Meta"].includes(e.key)) return true;
  if (e.key === "Escape") {
    closeHints();
    return true;
  }
  if (e.key === "Backspace") {
    shown.typed = shown.typed.slice(0, -1);
  } else {
    const next = shown.typed + e.key.toUpperCase();
    const fits = shown.hints.filter((h) => h.label.startsWith(next) && h.el.isConnected);
    if (!fits.length) return false;
    const hit = fits.find((h) => h.label === next);
    if (hit) {
      closeHints();
      press(hit.el);
      return true;
    }
    shown.typed = next;
  }
  for (const h of shown.hints) [...h.mark.children].forEach((c, i) => c.classList.toggle("on", i < (shown?.typed.length ?? 0)));
  placeAll();
  return true;
}

export function press(el: HTMLElement) {
  if (el.matches(".xt")) {
    el.closest(".pane")?.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
    el.querySelector<HTMLElement>(".xterm-helper-textarea")?.focus();
    return;
  }
  el.focus();
  if (typing(el) || el.matches("[type=range]")) return;
  el.click();
  // Going to a terminal means typing there.
  if (el.matches(".rbtn,[role=tab],[data-does=swap]")) {
    setTimeout(() => {
      // The button may be gone with its screen.
      if ((el.isConnected && document.activeElement !== el) || document.querySelector("dialog[open]")) return;
      const pane = document.querySelector(".pane.foc") ?? document.querySelector(".pane");
      pane?.querySelector<HTMLElement>(".xterm-helper-textarea")?.focus();
    }, 150);
  }
}
