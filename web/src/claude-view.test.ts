import { expect, test } from "vitest";
import { below, hasAnswers, notices, onwards, question, taskView, working, uncovered } from "./claude-view";

test("what Claude is doing", () => {
  expect(working(["\x1b[31m✻\x1b[0m Reticulating… (24s · ↓ 1.1k tokens · thinking)", "  ⎿  Tip: one"])).toEqual({ what: "Reticulating…", facts: ["24s", "↓ 1.1k tokens", "thinking"], tasks: [], state: "works" });
  expect(working(["· Writing tests…", "  ⎿  ✔ Plan", "     ◼ Write", "     ◻ Run"])?.tasks.map((t) => t.state)).toEqual(["done", "now", "open"]);
  expect(working([])).toBeNull();
  const notice = `${" ".repeat(34)}✔ Update installed · Restart to update`;
  expect(working(["✻ Waiting for \x1b[1m1\x1b[0m background agent to finish", notice])).toEqual({ what: "Waiting for 1 background agent to finish", facts: [], tasks: [], state: "waits" });
  expect(notices(["✻ Waiting", notice])).toEqual(["✔ Update installed · Restart to update"]);
  expect(working([notice])).toBeNull();
  expect(working(["✻ Worked for 3s · done 12:18 PM · 1 shell still running"])).toEqual({ what: "Worked for 3s", facts: ["done 12:18 PM", "1 shell still running"], tasks: [], state: "over" });
});

test("mode, background work and agents, without the user's status line", () => {
  const b = below([
    "  Model: Opus 5.6 | Ctx: 249.1k",
    "  5h: 11.0% | Reset 12:10 pm",
    "  ⏵⏵ auto mode on · 4 background tasks · esc to interrupt · ← 2 agents · ↓ to manage",
    "",
    "  ● main",
    "  ○ general-purpose  Stopping unneeded soak.py runs                 4h 40m 34s · ↓ 122.8k tokens",
    "  ○ general-purpose  waiting on 1 shell · since 11:21 AM",
  ]);
  expect(b.mode).toBe("auto");
  expect(b.background).toEqual(["4 background tasks"]);
  expect(b.agents).toEqual([
    { name: "main", what: "", facts: "", here: true, label: "main" },
    { name: "general-purpose", what: "Stopping unneeded soak.py runs", facts: "4h 40m 34s · ↓ 122.8k tokens", here: false, label: "general-purpose  Stopping unneeded soak.py runs" },
    { name: "general-purpose", what: "waiting on 1 shell · since 11:21 AM", facts: "", here: false, label: "general-purpose  waiting on 1 shell · since 11:21 AM" },
  ]);
  expect(below(["  ⏸ manual mode on"]).mode).toBe("ask");
  expect(b.elsewhere).toBe("2 agents");
  // A low terminal has no room for the line with the mode, and nothing may be claimed then.
  expect(below([]).mode).toBe(null);
  expect(below(["  Model: Opus 5.6 | Ctx: 249.1k"]).mode).toBe(null);
  expect(below(["  Model: Opus 5.6", "  esc to interrupt"]).mode).toBe("ask");
  expect(below(["  ? for shortcuts"])).toEqual({ mode: "ask", background: [], agents: [], elsewhere: null, above: 0, more: 0 });
  expect(below(["  ⏵⏵ auto mode on", "", "  ◯ main", "❯ ● general-purpose  Measuring agent opera… 5h 32m 29s · ↓ 210.9k tokens"]).agents[1]).toEqual({ name: "general-purpose", what: "Measuring agent opera…", facts: "5h 32m 29s · ↓ 210.9k tokens", here: true, label: "general-purpose  Measuring agent opera…" });
});

test("several questions, one with boxes to tick", () => {
  const q = question(["  Ask  Drink ✔   Fruits   Submit", "", "  Which fruits?", "  ❯ 1. [✔] Apple", "           Red.", "    2. [ ] Banana", "    3. [ ] Type something else", "       Next", "", "  ↑/↓ to navigate · space to toggle · esc to cancel"]);
  expect(q.steps).toEqual([{ name: "Drink", done: true }, { name: "Fruits", done: false }, { name: "Submit", done: false }]);
  expect(q.title).toBe("Which fruits?");
  expect(q.choices.map((c) => [c.text, c.about, c.checked, c.own])).toEqual([["Apple", "Red.", true, false], ["Banana", "", false, false], ["Type something else", "", false, true]]);
});

test("the button below boxes to tick presses what goes on", () => {
  const ticks = real("ticks");
  expect(ticks).toMatchObject({ steps: [], title: "Which fruits?", about: [], end: { submits: true, at: true } });
  expect(ticks.choices.map((c) => [c.text, c.checked])).toEqual([["Apple", true], ["Banana", false], ["Cherry", false], ["Mango", false], ["Type something else", false]]);
  expect(ticks.choices[3]?.about).toMatch(/into drinks\.$/);
  expect(onwards(ticks)).toEqual(["right", "enter"]);
  const low = real("ticks-low");
  expect(low.choices.map((c) => c.text)).toEqual(["Apple", "Banana", "Cherry"]);
  expect([low.more, onwards(low)]).toEqual(["2 more options", ["right", "enter"]]);

  // Several questions: an Enter too many would tick something in the next one.
  const several = real("ticks-several");
  expect(several.steps).toEqual([{ name: "Fresh fruits", done: true }, { name: "Roasted nuts", done: false }, { name: "Green teas", done: false }, { name: "Submit", done: false }]);
  expect(several).toMatchObject({ title: "Which fruits?", about: [], end: { submits: false, at: true } });
  expect(onwards(several)).toEqual(["enter"]);
  const from = (mark: string, own: string) => onwards(question(["  Ask  Fruits   Nuts   Submit", "", "  Which fruits?", ` ${mark} 1. [ ] Apple`, own, "       Next"]));
  expect(from("❯", "   2. [ ] Type something else")).toEqual(["right"]);
  expect(from(" ", " ❯ 2. [ ] Type something else")).toEqual(["right"]);
  expect(onwards(question(["  Which fruits?", "   1. [ ] Apple", " ❯ 2. [✔] Type something else", "      Next"]))).toEqual(["enter"]);
});

test("a permission", () => {
  const q = question([" Bash command", "", "   1. not a choice", "   rm -r build", "   Clean up", "", " Do you want to proceed?", " ❯ 1. Yes", "   2. No", "", " Esc to cancel"]);
  expect(q.title).toBe("Do you want to proceed?");
  expect(q.about.map((l) => l.trim())).toEqual(["Bash command", "", "1. not a choice", "rm -r build", "Clean up"]);
  expect(q.choices.map((c) => c.text)).toEqual(["Yes", "No"]);
});

// The same files that the program reads its screens from.
const screens = import.meta.glob<string>("../../crates/claude/tests/screens/*.ask", { query: "?raw", import: "default", eager: true });
const real = (name: string) => question((screens[`../../crates/claude/tests/screens/${name}.ask`] ?? "").trimEnd().split("\n"));
const texts = (name: string) => real(name).choices.map((c) => c.text);

test("questions as Claude Code shows them", () => {
  const agent = real("agent");
  expect(agent.title).toBe("Do you want to proceed?");
  expect(agent.about[0]?.trim()).toBe("Bash command · from the general-purpose agent");
  expect(agent.about.join("\n")).toContain("A variable in this command");
  expect(agent.about.join("\n")).not.toMatch(/esc to|ctrl\+x|vps-ops|╌|│/);
  expect(agent.choices.map((c) => [c.text, c.about])).toEqual([["Yes", ""], ["Yes, and switch to auto mode", "auto mode handles these prompts for you"], ["No", ""]]);

  expect(texts("bash").map((t) => t.replace(/\/home\S+/, "FOLDER"))).toEqual(["Yes", "Yes, and always allow access to FOLDER from this project", "Yes, and switch to auto mode", "No"]);
  expect(texts("edit")).toEqual(["Yes", "Yes, and switch to accept edits (auto-approve file edits and common file commands) for this session (shift+tab)", "No"]);
  expect(real("edit").about.join("\n")).toContain("1 +one = 2");
  expect(real("edit").title).toBe("Do you want to make this edit to note.py?");
});

test("a question in a low and narrow window", () => {
  const q = real("narrow");
  expect(q.title).toBe("Do you want to proceed?");
  expect(q.choices.map((c) => [c.text, c.about])).toEqual([["Yes", ""], ["Yes, and switch to auto mode", "auto mode handles these prompts for you"], ["No", ""]]);
  expect(q.more).toBe("4 more lines");
  const ask = real("ask");
  expect(ask.title).toMatch(/^Which database should .* familiarity with tools\?$/);
  expect(ask.about).toEqual([]);
  expect(ask.choices.map((c) => [c.text, c.own])).toEqual([["PostgreSQL (Recommended)", false], ["MongoDB", false], ["DynamoDB", false], ["Type something else", true]]);
  expect(ask.choices[0]?.about).toBe("Mature relational database with strong ACID transactions, rich SQL support, and a wide ecosystem.");
});

test("a plan, menus and lists without numbers", () => {
  const plan = real("plan");
  expect(plan.title).toBe("Would you like to proceed?");
  expect(plan.about.join("\n")).toContain("1. Read note.py");
  expect(plan.choices.map((c) => [c.text, c.own])).toEqual([["Yes, and use auto mode", false], ["Yes, manually approve edits", false], ["Tell Claude what to change", true]]);
  const model = real("model");
  expect(model.title).toBe("Select model");
  expect(model.choices.map((c) => c.text)).toEqual(["Default (recommended)", "Opus 5.6", "Fable 5.2", "Sonnet 5.6", "Haiku 5.5 ✔"]);
  expect(model.choices.at(-1)).toMatchObject({ about: "Fastest for quick answers", at: true });
  const trust = real("trust");
  expect(trust.title).toBe("Trust this folder?");
  expect(trust.choices.map((c) => [c.key, c.text, c.at])).toEqual([[null, "No, exit", true], [null, "Yes, I trust this folder", false]]);
  // Not understood as choices: shown as they are, with keys.
  for (const name of ["config", "resume", "perms"]) {
    expect(real(name).choices).toEqual([]);
    expect(real(name).title).not.toBe("");
  }
});

test("the mode stays known while Claude's own list covers it", () => {
  const before = ["  ⏵⏵ auto mode on · 3 background tasks · ↓ to manage", "", "  ● main", "  ◯ general-purpose  One: a"];
  const list = ["  enter to view · x to stop · ctrl+x ctrl+k to stop all agents", "", "  ● main", "❯ ◯ general-purpose  One: a"];
  expect(below(list).mode).toBe(null);
  expect(below(uncovered(list, before))).toMatchObject({ mode: "auto", background: ["3 background tasks"] });
  expect(uncovered(list, [])).toEqual(list);
  const tasks = ["  ⏸ plan mode on · 3 background tasks · enter to view tasks"];
  expect(uncovered(tasks, before)).toEqual(tasks);
});

test("a list of agents that is longer than Claude shows", () => {
  const b = below(["  ⏵⏵ auto mode on · 8 background tasks · ← 2 agents · ↓ to manage", "", "  ● main                    ↑ 2 more", "  ○ general-purpose  Reading route gate tests      1m 8s · ↓ 208.3k tokens", "  ↓ 1 more", ""]);
  expect(b).toMatchObject({ above: 2, more: 1, background: ["8 background tasks"] });
  expect(b.agents.map((a) => [a.name, a.what])).toEqual([["main", ""], ["general-purpose", "Reading route gate tests"]]);
});

test("Claude's list of background commands", () => {
  const view = (name: string) => taskView((screens[`../../crates/claude/tests/screens/${name}.ask`] ?? "").trimEnd().split("\n"));
  const rows = (at: boolean) => [{ name: "sleep 911", at }, { name: "sleep 911", at: false }];
  expect(view("tasks-list")).toEqual({ rows: rows(true), list: true, at: 0 });
  // The mark is below them, where nothing can be stopped.
  expect(view("tasks-earlier")).toEqual({ rows: rows(false), list: true, at: null });
  expect(view("tasks-one")).toEqual({ rows: [{ name: "sleep 911", at: true }], list: false, at: 0 });
  expect(view("tasks-described")).toEqual({ rows: [{ name: "Wait for the second server", at: true }], list: false, at: 0 });
  for (const other of ["bash", "model", "resume", "config", "plan", "perms"]) expect(view(other)).toBeNull();
});

test("a Claude that starts does not ask", () => {
  expect(hasAnswers(["sam@lark:~$ claude --resume a", "Opening the chat…"])).toBe(false);
  expect(hasAnswers(["Resume from a summary?", "", "❯ 1. Resume from summary", "  2. Resume full session as-is"])).toBe(true);
});
