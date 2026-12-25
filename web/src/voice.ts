// Speaking into the message box. The browser writes down what it hears on this computer: no sound leaves it.

/** The parts of the Web Speech API that TypeScript does not know. */
interface Recognizer {
  lang: string;
  continuous: boolean;
  interimResults: boolean;
  processLocally: boolean;
  phrases?: unknown;
  onstart: (() => void) | null;
  onresult: ((e: { results: Results }) => void) | null;
  onerror: ((e: { error: string }) => void) | null;
  onend: (() => void) | null;
  start(): void;
  stop(): void;
  abort(): void;
}
type Results = ArrayLike<ArrayLike<{ transcript: string }>>;
interface Speech {
  new (): Recognizer;
  available(o: Wanted): Promise<"unavailable" | "downloadable" | "downloading" | "available">;
  install(o: Wanted): Promise<boolean>;
}
interface Wanted {
  langs: string[];
  processLocally: true;
}
const has = globalThis as unknown as { SpeechRecognition?: Partial<Speech>; SpeechRecognitionPhrase?: new (phrase: string, boost: number) => unknown };
/** Browsers without `available` can only send the sound to a server. */
const speech = () => (has.SpeechRecognition?.available && has.SpeechRecognition.install ? (has.SpeechRecognition as Speech) : null);
export const canSpeak = () => !!speech();

/** Everything heard so far. The end of it may still change. */
export const wordsIn = (results: Results) =>
  Array.from(results, (r) => r[0]?.transcript.trim() ?? "")
    .filter(Boolean)
    .join(" ");
/** The text with `words` between its two parts, and where the cursor goes. */
export function between(before: string, words: string, after: string) {
  const start = before + (words && /\S$/.test(before) ? " " : "") + words;
  return { text: start + (words && /^[\p{L}\p{N}]/u.test(after) ? " " : "") + after, at: start.length };
}

const CODING = ["Claude", "git", "commit", "diff", "tmux", "npm", "cargo", "API", "JSON", "YAML", "regex", "OAuth", "localhost", "TypeScript", "async", "refactor", "repo", "README"];
/** Words to expect: of programming, and the names around this chat. */
export const hintsFor = (names: (string | null | undefined)[]) => [...new Set([...CODING, ...names.flatMap((n) => (n ?? "").split(/[^\p{L}\p{N}]+/u)).filter((w) => w.length > 2)])].slice(0, 60);
const BOOST = 3;

const QUIET = 60_000;
/** The download takes about 30 seconds. Some browsers, such as older Brave, offer it and then never answer. */
const SLOW = 90_000;
const noDownload = () =>
  "brave" in navigator
    ? "Brave did not deliver the speech download. Open DeskRoost in Google Chrome to speak"
    : "The speech download did not finish. Try again in a few minutes, or open DeskRoost in Google Chrome";
const WHY: Record<string, string> = {
  "not-allowed": "The microphone is not allowed for this page. Change that with the icon left of the address",
  "service-not-allowed": "This browser does not allow turning speech into text",
  "audio-capture": "No microphone was found",
};

export type Voice = "off" | "download" | "start" | "on";
export interface Listening {
  /** The last words still come. */
  stop(): void;
  /** Nothing comes any more. */
  drop(): void;
}
interface Hears {
  state(now: Exclude<Voice, "off">): void;
  /** All words since the start, again each time. */
  words(all: string): void;
  /** Once. With a reason when it did not end on request. */
  end(why: string | null): void;
}

/** Listens until it is stopped or a minute has passed without words. Has to begin with a click or a key, or the browser refuses the download. */
export function listen(hints: string[], on: Hears): Listening {
  let over = false;
  let stopping = false;
  let hinted = true;
  let running: Recognizer | null = null;
  /** Heard before the browser ended a round by itself. */
  let earlier = "";
  let now = "";
  let quiet: ReturnType<typeof setTimeout> | undefined;
  const all = () => [earlier, now].filter(Boolean).join(" ");
  const end = (why: string | null) => {
    if (over) return;
    over = true;
    clearTimeout(quiet);
    running?.abort();
    on.end(why);
  };
  const wait = () => {
    clearTimeout(quiet);
    quiet = setTimeout(() => end("Stopped listening: no words for a minute"), QUIET);
  };
  const round = (Kind: Speech, lang: string) => {
    if (over) return;
    if (stopping) return end(null);
    const r = new Kind();
    running = r;
    r.lang = lang;
    r.continuous = true;
    r.interimResults = true;
    r.processLocally = true;
    const Phrase = has.SpeechRecognitionPhrase;
    if (hinted && Phrase && "phrases" in r) {
      try {
        r.phrases = hints.map((h) => new Phrase(h, BOOST));
      } catch {
        hinted = false;
      }
    }
    r.onstart = () => !over && on.state("on");
    r.onresult = (e) => {
      if (over) return;
      now = wordsIn(e.results);
      if (!stopping) wait();
      on.words(all());
    };
    r.onerror = ({ error }) => {
      // The round ends by itself, and the next one begins.
      if (error === "no-speech") return;
      if (error === "phrases-not-supported" && hinted) hinted = false;
      // Another tab listens now.
      else if (error === "aborted") end(null);
      else end(WHY[error] ?? `Listening failed: ${error}`);
    };
    r.onend = () => {
      if (over) return;
      earlier = all();
      now = "";
      if (stopping) end(null);
      else setTimeout(() => round(Kind, lang), 200);
    };
    try {
      r.start();
    } catch (e) {
      end(`Listening failed: ${e instanceof Error ? e.message : e}`);
    }
  };
  const begin = async () => {
    const Kind = speech();
    if (!Kind) return end("This browser cannot turn speech into text on this computer");
    const mine = navigator.language || "en-US";
    // Some know only one English.
    const langs = mine.startsWith("en") && mine !== "en-US" ? [mine, "en-US"] : [mine];
    const found = await Promise.all(langs.map(async (lang) => ({ lang, is: await Kind.available({ langs: [lang], processLocally: true }) })));
    if (over) return;
    const best = found.find((f) => f.is === "available") ?? found.find((f) => f.is !== "unavailable");
    if (!best) return end(`This browser cannot turn ${mine} into text on this computer`);
    if (best.is !== "available") {
      on.state("download");
      quiet = setTimeout(() => end(noDownload()), SLOW);
      const got = await Kind.install({ langs: [best.lang], processLocally: true });
      if (over) return;
      if (!got) return end(noDownload());
    }
    wait();
    round(Kind, best.lang);
  };
  on.state("start");
  begin().catch((e: unknown) => end(`Listening failed: ${e instanceof Error ? e.message : "no answer from the browser"}`));
  return {
    stop: () => {
      if (stopping || !running) return end(null);
      stopping = true;
      running.stop();
      // Not every browser says that it has ended.
      clearTimeout(quiet);
      quiet = setTimeout(() => end(null), 2000);
    },
    drop: () => end(null),
  };
}
