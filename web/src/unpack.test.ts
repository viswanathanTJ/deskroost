import { expect, test } from "vitest";
import { Unpacker } from "./unpack";

function message(kind: number, body: Uint8Array): Uint8Array<ArrayBuffer> {
  const all = new Uint8Array(5 + body.length);
  all[0] = kind;
  new DataView(all.buffer).setUint32(1, body.length);
  all.set(body, 5);
  return all;
}

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));

test("messages come back whole, whatever pieces they arrive in", async () => {
  const text = (s: string) => message(0, new TextEncoder().encode(s));
  const numbers = new Uint8Array(200_000).map((_, i) => (i * 31) ^ (i >> 7));
  const all = new Blob([text('{"a":"பணி"}'), message(1, numbers), message(1, new Uint8Array()), text("{}")]);
  const packed = await new Response(all.stream().pipeThrough(new CompressionStream("deflate-raw"))).arrayBuffer();
  const got: (string | ArrayBuffer)[] = [];
  const u = new Unpacker((m) => got.push(m), () => got.push("failed"));
  for (let i = 0; i < packed.byteLength; i += 7) u.add(packed.slice(i, i + 7));
  for (let i = 0; i < 100 && got.length < 4; i++) await wait(20);
  expect(got.length).toBe(4);
  expect(got[0]).toBe('{"a":"பணி"}');
  expect(new Uint8Array(got[1] as ArrayBuffer)).toEqual(numbers);
  expect((got[2] as ArrayBuffer).byteLength).toBe(0);
  expect(got[3]).toBe("{}");
});

test("a damaged stream is reported once", async () => {
  let failed = 0;
  const u = new Unpacker(() => {}, () => failed++);
  u.add(new Uint8Array([7, 255, 255, 255, 255, 1]).buffer);
  await wait(100);
  expect(failed).toBe(1);
});
