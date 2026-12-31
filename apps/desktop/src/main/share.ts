import type { Permissions } from "@srd/client";
import { execFile, spawn, type ChildProcess } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { promisify } from "node:util";
import { app } from "electron";

/** Messages of `srd-host app`. See crates/srd-host/src/ipc.rs. */
export type Request =
  | { do: "status" | "pair" | "reject" | "disconnect" }
  | { do: "confirm"; permissions: Permissions }
  | { do: "set_permissions"; device: string; permissions: Permissions }
  | { do: "revoke"; device: string };

export type Answer =
  | { type: "ok" }
  | { type: "error"; message: string }
  | { type: "link"; link: string }
  | { type: "paired"; name: string }
  | ({ type: "status" } & Status);

export interface Status {
  name: string;
  server: string;
  connected: boolean;
  viewer: string | null;
  devices: { id: string; name: string; permissions: Permissions }[];
}

type HostEvent = {
  type: "event";
  event: "pair_requested" | "pair_cancelled" | "session_started" | "session_ended";
  name: string;
  code?: string;
};

export interface Setup {
  server: string;
  token: string;
  name: string;
}

export interface ShareState {
  setUp: boolean;
  enabled: boolean;
  error: string;
  status: Status | null;
  /** Name of a device that waits for a decision. */
  request: { name: string; code: string } | null;
  /** Pairing was stopped because two devices used one link. */
  usedTwice: boolean;
}

interface Options {
  home: string;
  changed: () => void;
  pairRequested: () => void;
}

const RESTART_AFTER = 10_000;

function program(): string {
  const name = process.platform === "win32" ? "srd-host.exe" : "srd-host";
  if (app.isPackaged) return join(process.resourcesPath, name);
  return join(app.getAppPath(), "../../target", process.env.SRD_PROFILE ?? "debug", name);
}

/** Runs the bundled host, which makes this computer available. */
export class Share {
  state: ShareState;
  #child: ChildProcess | undefined;
  /** The host answers in order. */
  #waiting: ((answer: Answer) => void)[] = [];
  #restart: NodeJS.Timeout | undefined;
  #refresh: NodeJS.Timeout | undefined;

  constructor(readonly options: Options) {
    this.state = {
      setUp: existsSync(join(options.home, "settings.json")),
      enabled: false,
      error: "",
      status: null,
      request: null,
      usedTwice: false,
    };
  }

  get #env() {
    return { ...process.env, SRD_HOME: this.options.home };
  }

  get #switch() {
    return join(this.options.home, "sharing");
  }

  #set(change: Partial<ShareState>): void {
    this.state = { ...this.state, ...change };
    this.options.changed();
  }

  async setUp({ server, token, name }: Setup): Promise<void> {
    const values = [server, token, name].map((v) => String(v).trim());
    // A leading dash or an empty value could be read as something else.
    if (values.some((v) => !v || v.startsWith("-"))) throw new Error("Fill in all three fields.");
    await mkdir(this.options.home, { recursive: true, mode: 0o700 });
    try {
      await promisify(execFile)(program(), ["setup", ...values], { env: this.#env });
    } catch (error) {
      const { stderr } = error as { stderr?: string };
      throw new Error(stderr?.trim().split("\n").at(-1) || "Setting up failed.");
    }
    this.#set({ setUp: true });
    await this.enable(true);
  }

  /** Continues sharing if it was on when the app last closed. */
  async start(): Promise<void> {
    const on = await readFile(this.#switch, "utf8").catch(() => "");
    if (this.state.setUp && on === "on") await this.enable(true);
  }

  async enable(on: boolean): Promise<void> {
    if (on) await writeFile(this.#switch, "on");
    else await rm(this.#switch, { force: true });
    if (!on) this.stop();
    this.#set({ enabled: on, error: "" });
    if (on && !this.#child) this.#run();
  }

  stop(): void {
    clearTimeout(this.#restart);
    clearInterval(this.#refresh);
    // The host exits when its input closes.
    this.#child?.stdin?.end();
    this.#child = undefined;
    this.#fail();
    this.state = { ...this.state, status: null, request: null };
  }

  #fail(): void {
    for (const done of this.#waiting.splice(0)) done({ type: "error", message: "Sharing is off." });
  }

  #run(): void {
    const args = ["app"];
    if (!app.isPackaged && process.env.SRD_TEST_PATTERN) args.push("--test-pattern");
    const child = spawn(program(), args, { env: this.#env, stdio: "pipe" });
    this.#child = child;
    let problem = "";
    child.on("error", (error) => (problem = error.message));
    child.stdin.on("error", () => {});
    createInterface(child.stderr).on("line", (line) => {
      problem = line.replace(/\x1b\[[0-9;]*m/g, "");
      if (!app.isPackaged) console.error(problem);
    });
    createInterface(child.stdout).on("line", (line) => {
      if (this.#child === child) this.#receive(JSON.parse(line) as Answer | HostEvent);
    });
    child.on("close", () => {
      if (this.#child !== child) return;
      this.stop();
      this.#set({ error: problem || "Sharing stopped unexpectedly." });
      this.#restart = setTimeout(() => {
        if (this.state.enabled) this.#run();
      }, RESTART_AFTER);
    });
    this.#refresh = setInterval(() => void this.refresh(), 2000);
    void this.refresh();
  }

  #receive(message: Answer | HostEvent): void {
    if (message.type !== "event") {
      this.#waiting.shift()?.(message);
      return;
    }
    if (message.event === "pair_requested") {
      this.#set({ request: { name: message.name, code: message.code ?? "" } });
      this.options.pairRequested();
    }
    if (message.event === "pair_cancelled") this.#set({ request: null, usedTwice: true });
    void this.refresh();
  }

  async refresh(): Promise<void> {
    const answer = await this.ask({ do: "status" });
    if (answer.type !== "status") return;
    if (JSON.stringify(answer) === JSON.stringify(this.state.status)) return;
    this.#set({ status: answer, ...(answer.connected && { error: "" }) });
  }

  ask(request: unknown): Promise<Answer> {
    const input = this.#child?.stdin;
    if (!input) return Promise.resolve({ type: "error", message: "Sharing is off." });
    const kind = (request as Request).do;
    if (kind === "pair" && this.state.usedTwice) this.#set({ usedTwice: false });
    return new Promise<Answer>((done) => {
      this.#waiting.push(done);
      input.write(`${JSON.stringify(request)}\n`);
    }).then((answer) => {
      if (kind === "confirm" || kind === "reject") this.#set({ request: null });
      if (kind !== "status" && kind !== "pair") void this.refresh();
      return answer;
    });
  }
}
