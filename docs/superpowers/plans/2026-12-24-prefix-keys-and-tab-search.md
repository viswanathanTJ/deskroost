# Prefix keys and tab search: implementation plan

> **For agentic workers:** use superpowers:executing-plans. Steps use checkboxes.

**Goal:** `Ctrl+;` then one key does everything, and `Ctrl+0` searches tabs, on Terminal and Chats.

**Architecture:** One table of keys (`command-keys.ts`, no page needed) says what a key does in each place. `keys.ts` waits for the
key and runs it. The list on the screen and the shortcut sheet are drawn from the same table. Tab search is an overlay.

**Tech stack:** React 19, TypeScript, vitest. No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-24-chat-workspace-design.md`. This is part 1 of 4. Then: Terminal without chat and the Chat
frame with files; git; terminals below. Keys for parts that do not exist yet (`f` `g` `t` `d` `b` `,` `.` `i`) come with those.

## Constraints

- The prefix is what `look.labels` holds (`Ctrl+Semicolon` unless changed). `Ctrl+A` and `Home` stay as they are.
- The list shows after 350 ms. No time limit after that: `Esc`, the prefix again, a click or another window ends it.
- `Esc` and the prefix again put the keyboard back where it was.

## Review focus

- `Ctrl+;`, `Ctrl+L`: the browser gets `Ctrl+L`, not the terminal.
- A keyboard that does not write Latin letters: the place of the key counts.
- An open dialog: the prefix shows labels there, since the keys act on what is behind it.
- `Ctrl` with the second key: never ours, so that browser keys work.
- A tab that closes while the search is open: choosing it says so and does not open another.

### Task 1: The table

**Files:** create `web/src/command-keys.ts`, `web/src/command-keys.test.ts`

**Produces:** `type Place = "terminal" | "chat" | "other"`; `type Does` (names of actions);
`TABLE: { keys: string[]; group: Group; does: Does; what: Partial<Record<Place, string>> }[]`; `doesOf(e, place): { does: Does; n?: number; way?: Way } | null`; `rowsFor(place)`.

- [x] Tests: each key at most once per place; `n`, `X`, `x`, `Tab`, `Space`, `ArrowLeft`, `4`; `z` is null in chat; Cyrillic `т` on `KeyN` is `next`; with `Ctrl`, `Alt` or `Meta` it is null
- [x] Implement, `npx vitest run src/command-keys.test.ts` passes

### Task 2: Last used tabs and search

**Files:** create `web/src/recent.ts`, `web/src/recent.test.ts`, `web/src/TabSearch.tsx`; modify `App.tsx`, `keys.ts`, `web.css`

**Produces:** `visited(list: string[], id: string): string[]`; `inOrder<T extends { id: string }>(tabs: T[], used: string[], here: string | null): T[]`;
`matches(text: string, query: string): boolean`; `usedTabs(pc)`; `openTab(id, other: boolean)`; overlay `"tabs"`.

- [x] Tests: last used first, the one in view last, never used in their own order; words in any order, all must fit
- [x] Implement; `Ctrl+0` opens and closes it

### Task 3: The prefix

**Files:** modify `keys.ts`, `nav.ts`, `hints.ts`, `prefix.ts`, `menus.tsx`, `App.tsx`, `web.css`, `Terminal.tsx`, `Chat.tsx`, `chat-parts.tsx`, `Settings.tsx`; create `KeyList.tsx`

- [x] `Ctrl+;` arms, then `doesOf` runs; `Space` shows the labels; tmux prefix `w` and `0` open tab search
- [x] Sheet, tooltips, Settings text, `docs/wiki/Shortcuts.md` and the verify notes name the new keys

### Task 4: Proof

- [x] `npx tsc --noEmit`, `npm test`; drive the demo: every key on both screens, focus after `Esc`, phone width
