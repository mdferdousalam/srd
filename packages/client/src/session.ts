import type {
  Action,
  Button,
  Display,
  EndReason,
  FromHost,
  InputEvent,
  Offer,
  Permissions,
  Reply,
  ToHost,
} from "@srd/protocol";
import { signOffer, verifyAnswer } from "./crypto.ts";
import { Emitter } from "./emitter.ts";
import type { ServerConnection } from "./server.ts";

const VERSION = 1;
const MAX_CLIPBOARD = 48 * 1024;
const CONNECT_TIMEOUT = 20_000;
/** Keep trying this long after a connection is lost. */
const RECONNECT_FOR = 60_000;

export type Status = "connecting" | "connected" | "reconnecting" | "ended";

export interface HostInfo {
  name: string;
  os: string;
  permissions: Permissions;
  displays: Display[];
  display: number | null;
}

interface Events {
  status: Status;
  info: HostInfo;
  stream: MediaStream;
  clipboard: string;
  inputBlocked: string;
}

const REASONS: Record<EndReason, string> = {
  closed: "The computer ended the session.",
  not_paired: "This device is no longer paired with that computer.",
  not_allowed: "That computer does not allow this device to connect.",
  busy: "Another device is using that computer.",
  capture_unavailable: "That computer cannot show its screen. Check its screen permission.",
  update_required: "One of the two devices needs an SRD update.",
  failed: "The connection failed.",
};

class Ended extends Error {}

/** A session with one host. It survives short network failures. */
export class Session extends Emitter<Events> {
  status: Status = "connecting";
  info: HostInfo | undefined;
  stream: MediaStream | undefined;
  /** Why the session ended, in words for the user. */
  message = "";
  /** Round trip to the host in milliseconds. */
  latency: number | undefined;
  pc: RTCPeerConnection | undefined;

  #channels: Record<string, RTCDataChannel> = {};
  #requests = new Map<number, (reply: Reply) => void>();
  #nextRequest = 1;
  #sequence = 0;
  #offer: Offer | undefined;
  #stopped = false;
  #lose: ((error: Error) => void) | undefined;

  constructor(
    readonly server: ServerConnection,
    readonly hostKey: string,
    readonly hostId: string,
    /** Without video the host does not capture its screen. */
    readonly video: boolean,
  ) {
    super();
    void this.#run();
  }

  async #run(): Promise<void> {
    let lostAt: number | undefined;
    let wait = 500;
    while (!this.#stopped) {
      try {
        await this.#attempt(() => {
          lostAt = undefined;
          wait = 500;
          this.#setStatus("connected");
        });
      } catch (error) {
        this.#cleanUp();
        if (this.#stopped) break;
        this.message = (error as Error).message;
        const wasConnected = this.status !== "connecting";
        lostAt ??= Date.now();
        if (error instanceof Ended || !wasConnected || Date.now() - lostAt > RECONNECT_FOR) break;
        this.#setStatus("reconnecting");
        await new Promise((r) => setTimeout(r, wait));
        wait = Math.min(wait * 2, 5000);
      }
    }
    this.#cleanUp();
    this.#setStatus("ended");
  }

  /** Resolves never; throws when the connection is lost. */
  async #attempt(onConnected: () => void): Promise<void> {
    await this.server.ready();
    const servers = await this.server.iceServers();
    if (this.#stopped) return;
    const pc = new RTCPeerConnection({
      iceServers: servers.map((s) => ({
        urls: s.urls,
        username: s.username ?? undefined,
        credential: s.credential ?? undefined,
      })),
    });
    this.pc = pc;
    const lost = new Promise<never>((_, reject) => (this.#lose = reject));
    lost.catch(() => {});
    const fail = (text: string) => this.#lose?.(new Error(text));

    if (this.video) {
      const { receiver } = pc.addTransceiver("video", { direction: "recvonly" });
      if ("jitterBufferTarget" in receiver) receiver.jitterBufferTarget = 0;
      pc.ontrack = ({ track, streams }) => {
        this.stream = streams[0] ?? new MediaStream([track]);
        this.emit("stream", this.stream);
      };
    }
    this.#channels = {
      control: pc.createDataChannel("control"),
      input: pc.createDataChannel("input"),
      clipboard: pc.createDataChannel("clipboard"),
      pointer: pc.createDataChannel("pointer", { ordered: false, maxRetransmits: 0 }),
    };
    const { control, clipboard } = this.#channels as Record<string, RTCDataChannel>;
    control!.onopen = () =>
      this.#send({ type: "hello", min_version: VERSION, max_version: VERSION });
    control!.onclose = () => fail("The connection closed.");
    control!.onmessage = ({ data }) => this.#onControl(parse<FromHost>(data), onConnected);
    clipboard!.onmessage = ({ data }) => {
      const text = parse<{ text: string }>(data)?.text;
      if (typeof text === "string") this.emit("clipboard", text);
    };
    pc.onconnectionstatechange = () => {
      if (pc.connectionState === "failed") fail("The connection was lost.");
    };

    const stopSignals = this.server.on("signal", ({ from, body }) => {
      if (from !== this.hostId) return;
      if (body.kind === "answer" && this.#offer) {
        if (!verifyAnswer(this.hostKey, this.server.me.id, this.#offer, body)) {
          // Someone between us changed the answer.
          this.#lose?.(new Ended("The connection could not be verified, so it was stopped."));
          return;
        }
        pc.setRemoteDescription({ type: "answer", sdp: body.sdp }).catch((e) => fail(String(e)));
      } else if (body.kind === "end" && body.session_id === this.#offer?.session_id) {
        this.#end(body.reason);
      }
    });
    const stopUnavailable = this.server.on("unavailable", ({ device }) => {
      if (device === this.hostId) fail("That computer is offline.");
    });
    const timer = setTimeout(() => {
      if (!this.info || this.status !== "connected") fail("The computer did not answer in time.");
    }, CONNECT_TIMEOUT);
    const ping = setInterval(() => this.#send({ type: "ping", time: performance.now() }), 1000);

    try {
      const waiting: string[] = [];
      let sent = false;
      const sendCandidate = (candidate: string) =>
        this.server.signal(this.hostId, {
          kind: "candidate",
          session_id: this.#offer!.session_id,
          candidate,
        });
      pc.onicecandidate = ({ candidate }) => {
        if (!candidate?.candidate) return;
        if (sent) sendCandidate(candidate.candidate);
        else waiting.push(candidate.candidate);
      };
      const description = await pc.createOffer();
      await pc.setLocalDescription(description);
      const now = Math.floor(Date.now() / 1000);
      const offer = signOffer(this.server.me, this.hostId, description.sdp!, now);
      this.#offer = offer;
      this.server.signal(this.hostId, { kind: "offer", ...offer });
      sent = true;
      waiting.forEach(sendCandidate);
      await lost;
    } finally {
      clearTimeout(timer);
      clearInterval(ping);
      stopSignals();
      stopUnavailable();
    }
  }

  #end(reason: EndReason): void {
    const text = REASONS[reason] ?? REASONS.failed;
    this.#lose?.(reason === "failed" ? new Error(text) : new Ended(text));
  }

  #onControl(message: FromHost | undefined, onConnected: () => void): void {
    switch (message?.type) {
      case "hello":
        this.info = { ...message };
        this.emit("info", this.info);
        if (this.status !== "connected") onConnected();
        break;
      case "display_selected":
        if (this.info) {
          this.info = { ...this.info, display: message.display };
          this.emit("info", this.info);
        }
        break;
      case "pong":
        this.latency = performance.now() - message.time;
        break;
      case "response":
        this.#requests.get(message.id)?.(message.result);
        this.#requests.delete(message.id);
        break;
      case "input_blocked":
        this.emit("inputBlocked", message.reason);
        break;
      case "goodbye":
        this.#end(message.reason);
        break;
    }
  }

  #send(message: ToHost): void {
    this.#write("control", message);
  }

  #write(channel: string, message: unknown): void {
    const target = this.#channels[channel];
    if (target?.readyState === "open") target.send(JSON.stringify(message));
  }

  #setStatus(status: Status): void {
    if (this.status === status) return;
    this.status = status;
    this.emit("status", status);
  }

  #cleanUp(): void {
    for (const done of this.#requests.values()) {
      done({ kind: "failed", message: "The connection was lost." });
    }
    this.#requests.clear();
    this.#channels = {};
    if (this.pc) {
      this.pc.onconnectionstatechange = null;
      this.pc.close();
      this.pc = undefined;
    }
  }

  input(event: InputEvent): void {
    if (event.type === "text" && event.text.length > 256) {
      // The host refuses long texts. Splits between characters, never inside one.
      const characters = [...event.text];
      for (let i = 0; i < characters.length; i += 128) {
        this.#write("input", { type: "text", text: characters.slice(i, i + 128).join("") });
      }
      return;
    }
    this.#write("input", event);
  }

  /** `x` and `y` run from 0 to 1 across the display. */
  pointer(x: number, y: number): void {
    // Old positions are worthless, so none are queued.
    if ((this.#channels.pointer?.bufferedAmount ?? 0) > 1024) return;
    this.#sequence = (this.#sequence + 1) >>> 0;
    this.#write("pointer", { seq: this.#sequence, x: position(x), y: position(y) });
  }

  button(button: Button, down: boolean, x: number, y: number): void {
    this.input({ type: "button", button, down, x: position(x), y: position(y) });
  }

  sendClipboard(text: string): void {
    if (new TextEncoder().encode(text).length <= MAX_CLIPBOARD) this.#write("clipboard", { text });
  }

  selectDisplay(display: number): void {
    this.#send({ type: "select_display", display });
  }

  request(action: Action): Promise<Reply> {
    if (this.#channels.control?.readyState !== "open") {
      return Promise.resolve({ kind: "failed", message: "Not connected." });
    }
    const id = this.#nextRequest++;
    return new Promise((resolve) => {
      this.#requests.set(id, resolve);
      this.#send({ type: "request", id, action });
      setTimeout(() => {
        if (this.#requests.delete(id)) resolve({ kind: "failed", message: "No answer." });
      }, 15_000);
    });
  }

  close(): void {
    if (this.#stopped) return;
    this.#stopped = true;
    if (this.#offer) {
      const { session_id } = this.#offer;
      this.server.signal(this.hostId, { kind: "end", session_id, reason: "closed" });
    }
    this.#lose?.(new Error("closed"));
  }
}

/** Screen position from 0 to 1, as the protocol's 16-bit number. */
export const position = (v: number): number => Math.round(Math.min(1, Math.max(0, v)) * 65535);

function parse<T>(data: unknown): T | undefined {
  try {
    const text = typeof data === "string" ? data : new TextDecoder().decode(data as ArrayBuffer);
    return JSON.parse(text) as T;
  } catch {
    return undefined;
  }
}
