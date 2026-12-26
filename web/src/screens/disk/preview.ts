import { nameOf } from "../../files";

export type Kind = "page" | "markdown" | "pdf" | "image" | "video" | "audio" | "text";
const ENDINGS: Partial<Record<Kind, string>> = {
  page: "html htm",
  markdown: "md markdown mdown mkd",
  pdf: "pdf",
  image: "png jpg jpeg gif webp avif bmp ico svg",
  video: "mp4 m4v webm ogv mov mkv",
  audio: "mp3 m4a ogg oga opus wav flac",
};
/** By the ending. The hub looks inside everything it calls `text` here. */
export function kindOf(path: string): Kind {
  const ending = /\.([^.]+)$/.exec(nameOf(path))?.[1]?.toLowerCase() ?? "";
  for (const [kind, all] of Object.entries(ENDINGS)) if (all.split(" ").includes(ending)) return kind as Kind;
  return "text";
}

/** The next width of a picture that is `width` wide. `null`: as wide as it fits, which is also the smallest. */
export function zoomed(width: number, by: number | "fit" | "real", fit: number, real: number): number | null {
  if (by === "fit") return null;
  const next = by !== "real" ? width * by : real > fit * 1.2 ? real : fit * 2.5;
  const most = Math.max(fit * 8, real * 4, 512);
  return next <= fit * 1.01 ? null : Math.min(next, most);
}

/** Where a link inside a file leads: `../a%20b.png#top` from `/x/y` is `/x/a b.png`. */
export function resolve(folder: string, link: string): string {
  let plain = link.replace(/[?#].*$/, "");
  try {
    plain = decodeURIComponent(plain);
  } catch {
    // A name with a bare percent sign.
  }
  const out: string[] = [];
  for (const part of (plain.startsWith("/") ? plain : `${folder}/${plain}`).split("/")) {
    if (part === "..") out.pop();
    else if (part && part !== ".") out.push(part);
  }
  return `/${out.join("/")}`;
}
