import sample from "../../crates/alerts/push.sample?raw";
import { expect, test } from "vitest";

// The example of RFC 8291, section 5.
const PUBLIC = "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
const PRIVATE = "q1dXpw3UpT5VOmu_cf_v6ih07Aems3njxI-JWgLcM94";
const AUTH = "BTBZMqHH6r4Tts7J_aSIgg";
const EXAMPLE =
  "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN";

const bytes = (t: string) => Uint8Array.from(atob(t.trim().replaceAll("-", "+").replaceAll("_", "/")), (c) => c.charCodeAt(0));
const url = (b: Uint8Array) => btoa(String.fromCharCode(...b)).replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "");
const utf8 = (t: string) => new TextEncoder().encode(t);
async function derive(input: BufferSource, salt: BufferSource, info: BufferSource, length: number) {
  const key = await crypto.subtle.importKey("raw", input, "HKDF", false, ["deriveBits"]);
  return crypto.subtle.deriveBits({ name: "HKDF", hash: "SHA-256", salt, info }, key, length * 8);
}

/** What a browser does with a push message. */
async function open(message: string): Promise<string> {
  const all = bytes(message);
  const end = 21 + (all[20] ?? 0);
  const [salt, from, sealed] = [all.slice(0, 16), all.slice(21, end), all.slice(end)];
  const curve = { name: "ECDH", namedCurve: "P-256" };
  const own = bytes(PUBLIC);
  const jwk = { kty: "EC", crv: "P-256", d: PRIVATE, x: url(own.slice(1, 33)), y: url(own.slice(33)) };
  const secret = await crypto.subtle.deriveBits(
    { name: "ECDH", public: await crypto.subtle.importKey("raw", from, curve, false, []) },
    await crypto.subtle.importKey("jwk", jwk, curve, false, ["deriveBits"]),
    256,
  );
  const input = await derive(secret, bytes(AUTH), new Uint8Array([...utf8("WebPush: info\0"), ...own, ...from]), 32);
  const key = await derive(input, salt, utf8("Content-Encoding: aes128gcm\0"), 16);
  const iv = await derive(input, salt, utf8("Content-Encoding: nonce\0"), 12);
  const aes = await crypto.subtle.importKey("raw", key, "AES-GCM", false, ["decrypt"]);
  const text = new Uint8Array(await crypto.subtle.decrypt({ name: "AES-GCM", iv }, aes, sealed));
  expect(text.at(-1)).toBe(2);
  return new TextDecoder().decode(text.slice(0, -1));
}

test("a browser can read the notifications of the hub", async () => {
  expect(await open(EXAMPLE)).toBe("When I grow up, I want to be a watermelon");
  expect(await open(sample)).toBe("lark: deskroost needs your input ✓");
});
