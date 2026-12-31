import type { Permissions, Signal } from "@srd/protocol";
import { deviceId, Identity, pairingCode, pairRequest, parseLink, verifyAccept } from "./crypto.ts";
import { Emitter } from "./emitter.ts";
import { ServerConnection } from "./server.ts";
import { Session } from "./session.ts";

/** Holds one string. It includes the private key, so use the system's secure storage. */
export interface SecureStorage {
  load(): Promise<string | null>;
  save(value: string): Promise<void>;
}

export interface Host {
  id: string;
  publicKey: string;
  name: string;
  server: string;
  permissions: Permissions;
}

interface Saved {
  secret: string;
  hosts: Host[];
}

/** Paired computers and the connections to their servers. */
export class Client extends Emitter<{ change: void }> {
  #connections = new Map<string, ServerConnection>();

  private constructor(
    readonly me: Identity,
    readonly name: string,
    readonly storage: SecureStorage,
    readonly saved: Saved,
  ) {
    super();
    for (const { server } of saved.hosts) this.#connect(server);
  }

  static async open(storage: SecureStorage, name: string): Promise<Client> {
    const text = await storage.load();
    // Broken data throws here. Replacing it silently would lose every pairing.
    const saved: Saved = text ? JSON.parse(text) : { secret: Identity.generateSecret(), hosts: [] };
    if (!text) await storage.save(JSON.stringify(saved));
    return new Client(new Identity(saved.secret), name, storage, saved);
  }

  get hosts(): readonly Host[] {
    return this.saved.hosts;
  }

  isOnline(host: Host): boolean {
    return this.#connections.get(host.server)?.online.has(host.id) ?? false;
  }

  isServerConnected(host: Host): boolean {
    return this.#connections.get(host.server)?.connected ?? false;
  }

  #connect(server: string, enrolToken?: string): ServerConnection {
    const existing = this.#connections.get(server);
    if (existing) return existing;
    const allowed = this.saved.hosts.filter((h) => h.server === server).map((h) => h.id);
    const connection = new ServerConnection(server, this.me, allowed, enrolToken);
    this.#connections.set(server, connection);
    const changed = () => this.emit("change", undefined);
    connection.on("presence", changed);
    connection.on("state", ({ error }) => {
      // Lets the next attempt start fresh, for example with a new token.
      if (error) this.#connections.delete(server);
      changed();
    });
    return connection;
  }

  /** The code that the other computer must show too. Empty if the link is wrong. */
  codeFor(text: string): string {
    try {
      return pairingCode(parseLink(text).hostKey, this.me.publicKey);
    } catch {
      return "";
    }
  }

  /** Waits for the person at the other computer to agree. */
  async pair(text: string): Promise<Host> {
    const link = parseLink(text);
    const id = deviceId(link.hostKey);
    const server = this.#connect(link.server, link.enrolToken);
    await server.ready();
    server.allow(id);
    const reply = new Promise<Signal>((resolve, reject) => {
      const timer = setTimeout(() => {
        stop();
        reject(new Error("No answer. The link may have expired."));
      }, 120_000);
      const stop = server.on("signal", ({ from, body }) => {
        if (from !== id || (body.kind !== "pair_accept" && body.kind !== "pair_reject")) return;
        clearTimeout(timer);
        stop();
        resolve(body);
      });
    });
    server.signal(id, { kind: "pair_request", ...pairRequest(link, this.me, this.name) });
    const body = await reply;
    if (body.kind !== "pair_accept") throw new Error("The other computer declined.");
    if (!verifyAccept(link, this.me, body)) {
      throw new Error("The answer could not be verified, so pairing was stopped.");
    }
    const host: Host = {
      id,
      publicKey: link.hostKey,
      name: body.host_name.slice(0, 64),
      server: link.server,
      permissions: body.permissions,
    };
    this.saved.hosts = [...this.saved.hosts.filter((h) => h.id !== id), host];
    await this.#save();
    return host;
  }

  async forget(host: Host): Promise<void> {
    this.#connections.get(host.server)?.revoke(host.id);
    this.saved.hosts = this.saved.hosts.filter((h) => h.id !== host.id);
    await this.#save();
  }

  openSession(host: Host, options: { video: boolean }): Session {
    const session = new Session(this.#connect(host.server), host.publicKey, host.id, options.video);
    session.on("info", ({ name, permissions }) => {
      if (host.name === name && same(host.permissions, permissions)) return;
      Object.assign(host, { name: name.slice(0, 64), permissions });
      void this.#save();
    });
    return session;
  }

  async #save(): Promise<void> {
    await this.storage.save(JSON.stringify(this.saved));
    this.emit("change", undefined);
  }

  close(): void {
    for (const connection of this.#connections.values()) connection.close();
    this.#connections.clear();
  }
}

const same = (a: Permissions, b: Permissions): boolean =>
  (Object.keys(b) as (keyof Permissions)[]).every((key) => a[key] === b[key]);
