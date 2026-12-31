import type { ErrorCode, FromServer, IceServer, Signal, ToServer } from "@srd/protocol";
import { signAuth, type Identity } from "./crypto.ts";
import { Emitter } from "./emitter.ts";

const FATAL: ErrorCode[] = ["auth_failed", "enrolment_required", "replaced_by_new_connection"];

export class ServerError extends Error {
  constructor(readonly code: ErrorCode) {
    super(
      code === "enrolment_required"
        ? "This device is not registered with the server, or the link expired."
        : code === "replaced_by_new_connection"
          ? "This device connected from somewhere else."
          : `The server refused the connection (${code}).`,
    );
  }
}

function endpoint(server: string): { url: string; name: string } {
  const name = server.replace(/:\d+$/, "");
  // Unencrypted connections are only for a server on this computer.
  const local = ["127.0.0.1", "localhost", "[::1]"].includes(name);
  return { url: `${local ? "ws" : "wss"}://${server}/v1/ws`, name };
}

interface Events {
  signal: { from: string; body: Signal };
  presence: { device: string; online: boolean };
  unavailable: { device: string };
  /** `error` is set when trying again will not help. */
  state: { connected: boolean; error?: ServerError };
}

/** A connection to one server. Reconnects until closed. */
export class ServerConnection extends Emitter<Events> {
  readonly online = new Set<string>();
  connected = false;
  #socket: WebSocket | undefined;
  #allowed = new Set<string>();
  #token: string | undefined;
  #closed = false;
  #retry = 1000;
  #timer: ReturnType<typeof setTimeout> | undefined;
  #iceWaiters: ((servers: IceServer[]) => void)[] = [];

  constructor(
    readonly server: string,
    readonly me: Identity,
    allowed: string[],
    enrolToken?: string,
  ) {
    super();
    this.#token = enrolToken;
    this.#allowed = new Set(allowed);
    this.#open();
  }

  #open(): void {
    const { url, name } = endpoint(this.server);
    const socket = new WebSocket(url);
    this.#socket = socket;
    let fatal: ServerError | undefined;
    socket.onmessage = ({ data }) => {
      let message: FromServer;
      try {
        message = JSON.parse(data as string);
      } catch {
        return;
      }
      if (message.type === "error" && FATAL.includes(message.code)) {
        fatal = new ServerError(message.code);
        socket.close();
        return;
      }
      if (message.type === "challenge") {
        this.send({
          type: "auth",
          public_key: this.me.publicKey,
          // Signs the name we dialled, never the one the server claims.
          signature: signAuth(this.me, name, message.nonce),
          enrol_token: this.#token ?? null,
        });
        return;
      }
      this.#handle(message);
    };
    socket.onclose = () => {
      if (this.#socket !== socket) return;
      this.#socket = undefined;
      this.connected = false;
      this.online.clear();
      this.emit("state", { connected: false, error: fatal });
      if (this.#closed || fatal) return;
      this.#timer = setTimeout(() => this.#open(), this.#retry);
      this.#retry = Math.min(this.#retry * 2, 30_000);
    };
  }

  #handle(message: FromServer): void {
    switch (message.type) {
      case "ready":
        this.connected = true;
        this.#retry = 1000;
        this.#token = undefined;
        for (const device of message.online) this.online.add(device);
        for (const device of this.#allowed) this.send({ type: "allow", device });
        this.emit("state", { connected: true });
        break;
      case "presence":
        if (message.online) this.online.add(message.device);
        else this.online.delete(message.device);
        this.emit("presence", message);
        break;
      case "signal":
        this.emit("signal", message);
        break;
      case "ice_servers":
        for (const done of this.#iceWaiters.splice(0)) done(message.ice_servers);
        break;
      case "error":
        if (message.code === "peer_unavailable" && message.device) {
          this.emit("unavailable", { device: message.device });
        }
        break;
    }
  }

  send(message: ToServer): void {
    if (this.#socket?.readyState === 1) this.#socket.send(JSON.stringify(message));
  }

  signal(to: string, body: Signal): void {
    this.send({ type: "signal", to, body });
  }

  allow(device: string): void {
    this.#allowed.add(device);
    this.send({ type: "allow", device });
  }

  revoke(device: string): void {
    this.#allowed.delete(device);
    this.send({ type: "revoke", device });
  }

  /** Relay passwords are short-lived, so each session asks for new ones. */
  iceServers(): Promise<IceServer[]> {
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error("The server did not answer.")), 5000);
      this.#iceWaiters.push((servers) => {
        clearTimeout(timer);
        resolve(servers);
      });
      this.send({ type: "get_ice_servers" });
    });
  }

  async ready(ms = 10_000): Promise<void> {
    if (this.connected) return;
    await new Promise<void>((resolve, reject) => {
      const finish = (error?: Error) => {
        clearTimeout(timer);
        stop();
        if (error) reject(error);
        else resolve();
      };
      const timer = setTimeout(() => finish(new Error("Cannot reach the server.")), ms);
      const stop = this.on("state", ({ connected, error }) => {
        if (connected) finish();
        else if (error) finish(error);
      });
    });
  }

  close(): void {
    this.#closed = true;
    clearTimeout(this.#timer);
    this.#socket?.close();
  }
}
