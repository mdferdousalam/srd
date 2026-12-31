import { expect, test } from "vitest";
import { decode, encode, random, transcript } from "../src/bytes.ts";
import { Identity, parseLink, signOffer, verifyAnswer } from "../src/crypto.ts";
import { usage } from "../src/keys.ts";

test("base64url matches Node and rejects bad input", () => {
  for (let n = 0; n < 70; n++) {
    const bytes = crypto.getRandomValues(new Uint8Array(n));
    expect(encode(bytes)).toBe(Buffer.from(bytes).toString("base64url"));
    expect(decode(encode(bytes), n)).toEqual(bytes);
  }
  expect(() => decode("AAA", 1)).toThrow();
  expect(() => decode("AB", 1)).toThrow(); // Leftover bits are set.
  expect(() => decode("A=", 1)).toThrow();
});

test("transcript separates fields", () => {
  const [a, b] = [new Uint8Array([1, 2]), new Uint8Array([3])];
  expect(transcript("x", [a, b])).not.toEqual(transcript("x", [b, a]));
});

test("answers from anyone but the host are rejected", () => {
  const [me, host] = [0, 1].map(() => new Identity(Identity.generateSecret()));
  const offer = signOffer(me!, host!.id, "sdp", 1);
  const forged = {
    session_id: offer.session_id,
    offer_nonce: offer.nonce,
    nonce: random(16),
    sdp: "attacker",
    signature: me!.sign(new Uint8Array()),
  };
  expect(verifyAnswer(host!.publicKey, me!.id, offer, forged)).toBe(false);
  expect(verifyAnswer(host!.publicKey, me!.id, offer, { ...forged, signature: "x" })).toBe(false);
});

test("bad links give a clear message", () => {
  for (const bad of ["", "https://example.com", "srd://pair?v=1&s=a&k=b&p=c&e=d"]) {
    expect(() => parseLink(bad)).toThrow("not an SRD pairing link");
  }
});

test("key codes follow the HID table", () => {
  expect([usage("KeyZ"), usage("Digit0"), usage("Slash"), usage("F12")]).toEqual([
    0x1d, 0x27, 0x38, 0x45,
  ]);
  expect([usage("ArrowUp"), usage("Numpad0"), usage("MetaRight"), usage("?")]).toEqual([
    0x52,
    0x62,
    0xe7,
    undefined,
  ]);
});
