import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { between, canSpeak, hintsFor, listen, wordsIn } from "./voice";

const results = (...said: string[]) => said.map((transcript) => [{ transcript }]);

/** Stands in for the browser. */
class Fake {
  static here = "available";
  static got = true;
  static asked: unknown[] = [];
  static made: Fake[] = [];
  static available = async (o: { langs: string[] }) => (o.langs[0] === "en-US" ? Fake.here : "unavailable");
  static install = async (o: unknown) => (Fake.asked.push(o), Fake.got);
  lang = "";
  processLocally = false;
  phrases: unknown[] = [];
  aborted = false;
  onstart?: () => void;
  onresult?: (e: unknown) => void;
  onerror?: (e: unknown) => void;
  onend?: () => void;
  constructor() {
    Fake.made.push(this);
  }
  start() {
    this.onstart?.();
  }
  stop() {
    this.onend?.();
  }
  abort() {
    this.aborted = true;
  }
}
const log: string[] = [];
const hears = {
  state: (s: string) => log.push(`[${s}]`),
  words: (w: string) => log.push(w),
  end: (why: string | null) => log.push(`end: ${why}`),
};
const last = () => Fake.made.at(-1)!;
beforeEach(() => {
  vi.useFakeTimers();
  Object.assign(Fake, { here: "available", got: true, asked: [], made: [] });
  log.length = 0;
  vi.stubGlobal("SpeechRecognition", Fake);
  vi.stubGlobal("SpeechRecognitionPhrase", class {});
  vi.stubGlobal("navigator", { language: "en-US" });
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});
const soon = () => vi.advanceTimersByTimeAsync(300);

test("words go where the cursor was", () => {
  expect(between("fix", "the login", "")).toEqual({ text: "fix the login", at: 13 });
  expect(between("fix ", "the login", "page")).toEqual({ text: "fix the login page", at: 13 });
  expect(between("", "hello", ", you")).toEqual({ text: "hello, you", at: 5 });
  expect(between("fix", "", "page")).toEqual({ text: "fixpage", at: 3 });
  expect(wordsIn(results("run the tests", " then show me ", ""))).toBe("run the tests then show me");
});

test("names around the chat are expected, once and without signs", () => {
  const hints = hintsFor(["desk-voice", "deskroost", null, "deskroost", "a-b"]);
  expect(hints.slice(-3)).toEqual(["desk", "voice", "deskroost"]);
});

test("the sound stays here, and a browser that cannot do that gets no button", async () => {
  expect(canSpeak()).toBe(true);
  listen([], hears);
  await soon();
  expect([last().processLocally, last().lang]).toEqual([true, "en-US"]);
  vi.stubGlobal("SpeechRecognition", class {});
  expect(canSpeak()).toBe(false);
});

test("words grow, and a round that ends by itself goes on", async () => {
  const l = listen(["git"], hears);
  await soon();
  last().onresult?.({ results: results("run") });
  last().onresult?.({ results: results("run the tests") });
  last().onend?.();
  await soon();
  expect(Fake.made).toHaveLength(2);
  last().onresult?.({ results: results("again") });
  l.stop();
  expect(log).toEqual(["[start]", "[on]", "run", "run the tests", "[on]", "run the tests again", "end: null"]);
});

test("nothing comes after it was dropped", async () => {
  const l = listen([], hears);
  await soon();
  l.drop();
  last().onresult?.({ results: results("late") });
  last().onend?.();
  await soon();
  expect(last().aborted).toBe(true);
  expect(log.slice(2)).toEqual(["end: null"]);
  expect(Fake.made).toHaveLength(1);
});

test("the download comes first, and another English will do", async () => {
  Fake.here = "downloadable";
  vi.stubGlobal("navigator", { language: "en-IN" });
  listen([], hears);
  await soon();
  expect(Fake.asked).toEqual([{ langs: ["en-US"], processLocally: true }]);
  expect(log).toEqual(["[start]", "[download]", "[on]"]);
});

test("a download that never ends is given up", async () => {
  Fake.here = "downloadable";
  const install = Fake.install;
  Fake.install = () => new Promise<boolean>(() => {});
  listen([], hears);
  await vi.advanceTimersByTimeAsync(89_000);
  expect(log).toEqual(["[start]", "[download]"]);
  await vi.advanceTimersByTimeAsync(2000);
  expect(log.pop()).toMatch(/download did not finish.*Google Chrome/);
  vi.stubGlobal("navigator", { language: "en-US", brave: {} });
  Fake.install = async () => false;
  listen([], hears);
  await soon();
  expect(log.pop()).toMatch(/^end: Brave did not/);
  Fake.install = install;
});

test("what goes wrong is said", async () => {
  vi.stubGlobal("navigator", { language: "xx" });
  listen([], hears);
  await soon();
  expect(log.pop()).toBe("end: This browser cannot turn xx into text on this computer");
  vi.stubGlobal("navigator", { language: "en-US" });
  listen([], hears);
  await soon();
  last().onerror?.({ error: "not-allowed" });
  expect(log.pop()).toMatch(/microphone is not allowed/);
  listen(["git"], hears);
  await soon();
  expect(last().phrases).toHaveLength(1);
  last().onerror?.({ error: "phrases-not-supported" });
  last().onend?.();
  await soon();
  expect(last().phrases).toEqual([]);
  await vi.advanceTimersByTimeAsync(60_000);
  expect(log.pop()).toBe("end: Stopped listening: no words for a minute");
});
