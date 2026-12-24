import type { Entry, Folder } from "../../space";

export interface Box<T> {
  item: T;
  x: number;
  y: number;
  w: number;
  h: number;
}

/** Fills a rectangle with boxes that are as square as possible. `size` must give sizes above 0, largest first. */
export function squarify<T>(items: T[], size: (item: T) => number, width: number, height: number): Box<T>[] {
  const boxes: Box<T>[] = [];
  let [x, y, w, h] = [0, 0, width, height];
  let left = items.reduce((sum, i) => sum + size(i), 0);
  let at = 0;
  while (at < items.length && w > 0 && h > 0) {
    const across = w >= h;
    const side = across ? h : w;
    const scale = (w * h) / left;
    let end = at;
    let sum = 0;
    let worst = Infinity;
    while (end < items.length) {
      const next = sum + size(items[end] as T);
      const depth = (next * scale) / side;
      // The row is as bad as its longest box; adding one helps until it does not.
      const ratios = items.slice(at, end + 1).map((i) => {
        const length = (size(i) * scale) / depth;
        return Math.max(depth / length, length / depth);
      });
      const now = Math.max(...ratios);
      if (now > worst) break;
      worst = now;
      sum = next;
      end++;
    }
    const depth = (sum * scale) / side;
    let along = 0;
    for (const item of items.slice(at, end)) {
      const length = (size(item) * scale) / depth;
      boxes.push(across ? { item, x, y: y + along, w: depth, h: length } : { item, x: x + along, y, w: length, h: depth });
      along += length;
    }
    if (across) [x, w] = [x + depth, w - depth];
    else [y, h] = [y + depth, h - depth];
    left -= sum;
    at = end;
  }
  return boxes;
}

export interface Tile {
  /** `null` stands for many small things together. */
  entry: Entry | null;
  bytes: number;
  /** Size of the box. Small things get a little more, so that they can be seen. */
  area: number;
  text: string;
}

const LARGE = 16;
const SMALLEST = 0.012;

export function tiles(folder: Folder): Tile[] {
  const total = folder.bytes || 1;
  const sized = folder.entries.filter((e) => e.bytes > 0);
  const large = sized.filter((e) => e.bytes / total >= SMALLEST).slice(0, LARGE);
  const all: Tile[] = large.map((e) => ({ entry: e, bytes: e.bytes, area: e.bytes, text: e.name }));
  const small = sized.slice(large.length);
  const together = (count: number, bytes: number, text: string) => {
    if (bytes > 0) all.push({ entry: null, bytes, area: Math.max(bytes, total * SMALLEST), text: `${count.toLocaleString()} ${text}` });
  };
  const { other_folders, other_files } = folder;
  together(
    small.length + other_folders.count + other_files.count,
    small.reduce((sum, e) => sum + e.bytes, 0) + other_folders.bytes + other_files.bytes,
    "smaller items",
  );
  return all.sort((a, b) => b.area - a.area);
}

/** The way from `root` to `path`, both included. `root` must hold `path`. */
export function trail(root: string, path: string): { path: string; name: string }[] {
  const base = root === "/" ? "" : root;
  const parts = path.slice(base.length).split("/").filter(Boolean);
  return [{ path: root, name: root }, ...parts.map((name, i) => ({ name, path: `${base}/${parts.slice(0, i + 1).join("/")}` }))];
}
export const inside = (root: string, path: string) => path === root || path.startsWith(root === "/" ? "/" : `${root}/`);
export const join = (folder: string, name: string) => `${folder === "/" ? "" : folder}/${name}`;
