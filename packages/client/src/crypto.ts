/** Must match crates/srd-proto byte for byte. The tests check it against the real host. */
import { p256 } from "@noble/curves/nist.js";
import { hmac } from "@noble/hashes/hmac.js";
import { sha256 } from "@noble/hashes/sha2.js";
import type { Answer, Offer, PairAccept, PairRequest, Permissions } from "@srd/protocol";
import { decode, encode, random, transcript, u64, utf8 } from "./bytes.ts";

export class Identity {
  readonly publicKey: string;
  readonly id: string;
  readonly #secret: Uint8Array;

  constructor(secret: string) {
    this.#secret = decode(secret, 32);
    this.publicKey = encode(p256.getPublicKey(this.#secret, false));
    this.id = deviceId(this.publicKey);
  }

  static generateSecret(): string {
    return encode(p256.utils.randomSecretKey());
  }

  sign(message: Uint8Array): string {
    return encode(p256.sign(message, this.#secret));
  }
}

export const deviceId = (publicKey: string): string => encode(sha256(decode(publicKey, 65)));

function verify(publicKey: string, message: Uint8Array, signature: string): boolean {
  try {
    return p256.verify(decode(signature, 64), message, decode(publicKey, 65), { lowS: false });
  } catch {
    return false;
  }
}

export const signAuth = (me: Identity, serverName: string, nonce: string): string =>
  me.sign(transcript("srd-auth-v1", [utf8(serverName), decode(nonce, 16)]));

export function signOffer(me: Identity, host: string, sdp: string, now: number): Offer {
  const offer = { session_id: random(16), timestamp: now, nonce: random(16), sdp };
  const message = transcript("srd-offer-v1", [
    decode(me.id, 32),
    decode(host, 32),
    decode(offer.session_id, 16),
    u64(offer.timestamp),
    decode(offer.nonce, 16),
    utf8(sdp),
  ]);
  return { ...offer, signature: me.sign(message) };
}

/** False means the server or network changed something. Never continue then. */
export function verifyAnswer(hostKey: string, me: string, offer: Offer, answer: Answer): boolean {
  if (answer.session_id !== offer.session_id || answer.offer_nonce !== offer.nonce) return false;
  const message = transcript("srd-answer-v1", [
    decode(me, 32),
    decode(deviceId(hostKey), 32),
    decode(offer.session_id, 16),
    decode(offer.nonce, 16),
    decode(answer.nonce, 16),
    utf8(answer.sdp),
  ]);
  return verify(hostKey, message, answer.signature);
}

export interface PairingLink {
  server: string;
  hostKey: string;
  secret: string;
  enrolToken: string;
}

export function parseLink(text: string): PairingLink {
  const match =
    /^srd:\/\/pair\?v=1&s=([A-Za-z0-9.\-:[\]]{1,255})&k=([\w-]+)&p=([\w-]+)&e=([\w-]+)$/.exec(
      text.trim(),
    );
  try {
    const [, server, hostKey, secret, enrolToken] = match!;
    decode(hostKey!, 65);
    decode(secret!, 16);
    decode(enrolToken!, 16);
    return { server: server!, hostKey: hostKey!, secret: secret!, enrolToken: enrolToken! };
  } catch {
    throw new Error("This is not an SRD pairing link.");
  }
}

const ORDER = ["view", "control", "clipboard", "files", "power", "terminal"] as const;

function proof(link: PairingLink, label: string, fields: Uint8Array[]): string {
  const all = [decode(link.hostKey, 65), ...fields];
  return encode(hmac(sha256, decode(link.secret, 16), transcript(label, all)));
}

export function pairRequest(link: PairingLink, me: Identity, name: string): PairRequest {
  const fields = [decode(me.publicKey, 65), utf8(name)];
  return { public_key: me.publicKey, name, proof: proof(link, "srd-pair-request-v1", fields) };
}

/** Six digits that both devices show, so that a person can compare them. */
export function pairingCode(hostKey: string, controllerKey: string): string {
  const fields = [decode(hostKey, 65), decode(controllerKey, 65)];
  const hash = sha256(transcript("srd-pair-code-v1", fields));
  const number = new DataView(hash.buffer, hash.byteOffset).getUint32(0) % 1_000_000;
  return String(number).padStart(6, "0").replace(/^.../, "$& ");
}

export function verifyAccept(link: PairingLink, me: Identity, accept: PairAccept): boolean {
  const bits = ORDER.reduce((sum, key, i) => sum | (accept.permissions[key] ? 1 << i : 0), 0);
  const fields = [decode(me.publicKey, 65), utf8(accept.host_name), new Uint8Array([bits])];
  return equal(proof(link, "srd-pair-accept-v1", fields), accept.proof);
}

/** Takes the same time wherever the strings differ. */
function equal(a: string, b: string): boolean {
  let difference = a.length ^ b.length;
  for (let i = 0; i < a.length; i++) difference |= a.charCodeAt(i) ^ b.charCodeAt(i);
  return difference === 0;
}

export type { Permissions };
