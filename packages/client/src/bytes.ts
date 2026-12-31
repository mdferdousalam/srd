import { randomBytes } from "@noble/hashes/utils.js";

const ALPHABET = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/** Unpadded base64url. Written out because React Native lacks a built-in one. */
export function encode(bytes: Uint8Array): string {
  let out = "";
  for (let i = 0; i < bytes.length; i += 3) {
    const n = (bytes[i]! << 16) | ((bytes[i + 1] ?? 0) << 8) | (bytes[i + 2] ?? 0);
    const chars = Math.min(4, bytes.length - i + 1);
    for (let c = 0; c < chars; c++) out += ALPHABET[(n >> (18 - 6 * c)) & 63];
  }
  return out;
}

/** Throws unless `text` is exactly `length` bytes. */
export function decode(text: string, length: number): Uint8Array {
  const out = new Uint8Array(length);
  let bits = 0;
  let held = 0;
  let at = 0;
  for (const char of text) {
    const value = ALPHABET.indexOf(char);
    if (value < 0) throw new Error("invalid base64url");
    bits = ((bits << 6) | value) & 0xffff;
    held += 6;
    if (held >= 8) {
      held -= 8;
      if (at >= length) throw new Error("wrong length");
      out[at++] = (bits >> held) & 0xff;
    }
  }
  if (at !== length || (bits & ((1 << held) - 1)) !== 0) throw new Error("wrong length");
  return out;
}

export const random = (length: number): string => encode(randomBytes(length));
export const utf8 = (text: string): Uint8Array => new TextEncoder().encode(text);

/** Joins fields so that no two different lists give the same bytes. */
export function transcript(label: string, fields: Uint8Array[]): Uint8Array {
  const all = [utf8(label), ...fields];
  const out = new Uint8Array(all.reduce((sum, f) => sum + 4 + f.length, 0));
  const view = new DataView(out.buffer);
  let at = 0;
  for (const field of all) {
    view.setUint32(at, field.length);
    out.set(field, at + 4);
    at += 4 + field.length;
  }
  return out;
}

export function u64(value: number): Uint8Array {
  const out = new Uint8Array(8);
  new DataView(out.buffer).setBigUint64(0, BigInt(value));
  return out;
}
