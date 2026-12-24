// Colours for source text. No real parser: comments, strings, numbers, keywords and names, which is enough to read by.

import { nameOf } from "./files";

/** `null` is plain text. */
export type Kind = "com" | "str" | "num" | "key" | "fun" | "type" | null;
export type Piece = [Kind, string];
interface Language {
  line: string[];
  /** Start and end of comments over several lines. */
  block: [string, string][];
  /** Longer ones first. Those in `long` go on over the end of a line. */
  quotes: string[];
  long: string[];
  words: Set<string>;
  /** Case does not matter. */
  loose?: boolean;
  /** Rust: `'a` is a lifetime, `'a'` a letter. */
  lifetimes?: boolean;
}
const words = (s: string) => new Set(s.split(" "));
const C = { line: ["//"], block: [["/*", "*/"]] as [string, string][], quotes: ['"', "'"], long: [] as string[] };
const HASH = { line: ["#"], block: [] as [string, string][], quotes: ['"', "'"], long: ['"', "'"] };
const SCRIPT =
  "abstract any as async await boolean break case catch class const continue debugger declare default delete do else enum export extends false finally for from function get if implements import in infer instanceof interface is keyof let namespace never new null number object of package private protected public readonly return satisfies set static string super switch symbol this throw true try type typeof undefined unknown var void while with yield";
const LANGUAGES: [string, Language][] = [
  ["rs", { ...C, quotes: ['"', "'"], long: ['"'], lifetimes: true, words: words("as async await bool break char const continue crate dyn else enum extern f32 f64 false fn for i128 i16 i32 i64 i8 if impl in isize let loop macro_rules match mod move mut pub ref return self Self static str struct super trait true type u128 u16 u32 u64 u8 union unsafe use usize where while") }],
  ["js jsx mjs cjs ts tsx mts cts", { ...C, quotes: ["`", '"', "'"], long: ["`"], words: words(SCRIPT) }],
  ["json jsonc json5 webmanifest", { ...C, words: words("true false null") }],
  ["go", { ...C, quotes: ["`", '"', "'"], long: ["`"], words: words("any bool break byte case chan const continue default defer else error fallthrough false float32 float64 for func go goto if import int int32 int64 interface iota map nil package range return rune select string struct switch true type uint uint32 uint64 var") }],
  ["c h cc cpp cxx hpp hh ino", { ...C, words: words("auto bool break case catch char class const constexpr continue default define delete do double else endif enum explicit extern false float for friend goto if ifdef ifndef include inline int long namespace new noexcept nullptr operator override private protected public return short signed sizeof static struct switch template this throw true try typedef typename union unsigned using virtual void volatile while") }],
  ["java kt kts cs swift scala groovy gradle dart php", { ...C, quotes: ['"""', '"', "'"], long: ['"""'], words: words("abstract as async await bool boolean break byte case catch char class const continue data def default defer do double else enum extends extension false final finally float for foreach fun func function get guard if implements import in init int interface internal is let long namespace new nil null object open out override package private protected protocol public readonly record return sealed self set short static string struct super switch this throw throws true try typealias using val var virtual void when where while yield") }],
  ["css scss sass less", { ...C, words: words("important media supports keyframes container layer import from to and not only") }],
  ["py pyi", { ...HASH, quotes: ['"""', "'''", '"', "'"], long: ['"""', "'''"], words: words("and as assert async await break case class continue def del elif else except False finally for from global if import in is lambda match None nonlocal not or pass raise return self True try while with yield") }],
  ["rb", { ...HASH, words: words("alias and begin break case class def do else elsif end ensure false for if in module next nil not or redo require rescue retry return self super then true undef unless until when while yield") }],
  ["sh bash zsh fish ksh bashrc zshrc profile", { ...HASH, words: words("alias begin break case continue do done elif else end esac eval exec exit export false fi for function if in local or and not return set shift source test then trap true unset until while") }],
  ["yaml yml toml conf cfg ini env properties service timer socket desktop gitignore dockerignore editorconfig", { ...HASH, long: [], words: words("true false null yes no on off") }],
  ["nix tf hcl pl pm r jl make mk makefile cmake dockerfile containerfile justfile", { ...HASH, long: [], words: words("ADD ARG CMD COPY else end ENTRYPOINT ENV EXPOSE false for FROM function if in include inherit let local my null output provider resource return RUN sub then true USER variable VOLUME while with WORKDIR") }],
  ["sql", { line: ["--"], block: [["/*", "*/"]], quotes: ["'", '"'], long: ["'"], loose: true, words: words("add all alter and as asc begin between by case check column commit constraint create cross default delete desc distinct drop else end exists false foreign from full group having if in index inner insert integer into is join key left like limit not null offset on or order outer primary references returning right rollback select set table text then true union unique update using values varchar view when where with") }],
  ["lua hs", { line: ["--"], block: [["--[[", "]]"], ["{-", "-}"]], quotes: ['"', "'"], long: [], words: words("and break case class data deriving do else elseif end false for function if import in instance let local module nil not of or repeat return then true type until where while") }],
  ["html htm xml svg vue svelte xhtml plist", { line: [], block: [["<!--", "-->"]], quotes: ['"'], long: ['"'], words: words("") }],
];
const BY_ENDING = new Map(LANGUAGES.flatMap(([endings, l]) => endings.split(" ").map((e) => [e, l] as const)));

/** By the name of the file. `null`: it stays plain. */
export function languageOf(path: string): Language | null {
  const name = nameOf(path).toLowerCase();
  return BY_ENDING.get(name.slice(name.lastIndexOf(".") + 1)) ?? null;
}

const NAME = /[\p{L}_$][\p{L}\p{N}_$]*/uy;
const NUMBER = /(?:0[xob][\da-f_]+|\d[\d_]*(?:\.\d[\d_]*)?(?:e[+-]?\d+)?)[a-z%\d]*/iy;
const LETTER = /'(?:\\(?:u\{[^}]*\}|x[\da-f]{2}|.)|[^\\'])'/iuy;

/** Line by line, and remembers a comment or text that goes on in the next one. */
export function painter(l: Language) {
  /** What ends it, and what it is. */
  let open: { end: string; kind: "com" | "str" } | null = null;
  return (line: string): Piece[] => {
    const out: Piece[] = [];
    const add = (kind: Kind, text: string) => {
      const last = out.at(-1);
      if (last && last[0] === kind) last[1] += text;
      else if (text) out.push([kind, text]);
    };
    const at = (r: RegExp, i: number) => {
      r.lastIndex = i;
      return r.exec(line)?.[0];
    };
    let i = 0;
    /** Up to its end, or the rest of the line. */
    const through = (from: number, begin: number) => {
      if (!open) return;
      let j = begin;
      while (j < line.length && !line.startsWith(open.end, j)) j += open.kind === "str" && line[j] === "\\" ? 2 : 1;
      const done = j < line.length;
      i = done ? j + open.end.length : line.length;
      add(open.kind, line.slice(from, i));
      if (done || (open.kind === "str" && !l.long.includes(open.end))) open = null;
    };
    through(0, 0);
    while (i < line.length) {
      const block = l.block.find(([start]) => line.startsWith(start, i));
      const quote = l.quotes.find((q) => line.startsWith(q, i));
      // In a shell or an address `#` and `//` also stand in the middle of a word.
      const comment = l.line.some((s) => line.startsWith(s, i)) && (l.line[0] !== "#" || i === 0 || /\s/.test(line[i - 1] ?? ""));
      if (block) {
        open = { end: block[1], kind: "com" };
        through(i, i + block[0].length);
      } else if (comment) {
        add("com", line.slice(i));
        i = line.length;
      } else if (quote === "'" && l.lifetimes) {
        const letter = at(LETTER, i);
        add(letter ? "str" : null, letter ?? "'");
        i += letter?.length ?? 1;
      } else if (quote) {
        open = { end: quote, kind: "str" };
        through(i, i + quote.length);
      } else {
        const name = at(NAME, i);
        const number = name ? undefined : at(NUMBER, i);
        const text = name ?? number ?? (line[i] as string);
        i += text.length;
        if (number) add("num", text);
        else if (!name) add(null, text);
        else if (l.words.has(l.loose ? text.toLowerCase() : text)) add("key", text);
        else add(/^!?\(/.test(line.slice(i, i + 2)) ? "fun" : /^\p{Lu}.*\p{Ll}/u.test(text) ? "type" : null, text);
      }
    }
    return out;
  };
}
