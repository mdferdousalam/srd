/** Starts the real Rust server and host, with a test picture. */
import { execFileSync, spawn, type ChildProcess } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const bin = resolve(import.meta.dirname, "../../../target", process.env.SRD_PROFILE ?? "debug");
const exe = process.platform === "win32" ? ".exe" : "";

const freePort = () =>
  new Promise<number>((done) => {
    const server = createServer().listen(0, "127.0.0.1", () => {
      const { port } = server.address() as { port: number };
      server.close(() => done(port));
    });
  });

async function until(check: () => Promise<boolean> | boolean): Promise<void> {
  for (let i = 0; i < 100; i++) {
    if (await check()) return;
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error("timed out");
}

export async function startWorld({ host = true, realScreen = false } = {}) {
  // Unix socket paths must stay short.
  const folder = mkdtempSync(join(process.platform === "win32" ? tmpdir() : "/tmp", "srd-"));
  const address = `127.0.0.1:${await freePort()}`;
  const env = {
    ...process.env,
    SRD_SERVER_NAME: "127.0.0.1",
    SRD_LISTEN: address,
    SRD_DB: join(folder, "db"),
    SRD_HOME: join(folder, "host"),
  };
  const children: ChildProcess[] = [];
  let log = "";
  const start = (name: string, ...args: string[]) => {
    const child = spawn(join(bin, name + exe), args, { env, stdio: "pipe" });
    child.stderr.on("data", (data: Buffer) => (log += data.toString()));
    children.push(child);
    return child;
  };
  const run = (name: string, ...args: string[]) =>
    execFileSync(join(bin, name + exe), args, { env, encoding: "utf8" }).trim();

  start("srd-server");
  await until(() =>
    fetch(`http://${address}/healthz`).then(
      (r) => r.ok,
      () => false,
    ),
  );
  if (host) {
    run("srd-host", "setup", address, run("srd-server", "enrol"), "Desk");
    start("srd-host", "run", ...(realScreen ? [] : ["--test-pattern"]));
    await until(() => {
      try {
        return run("srd-host", "status").includes("— connected");
      } catch {
        return false;
      }
    });
  }

  return {
    address,
    enrol: () => run("srd-server", "enrol"),
    /** Everything the programs logged. */
    log: () => log.replace(/\x1b\[[0-9;]*m/g, ""),
    host: (...args: string[]) => run("srd-host", ...args),
    /** Runs `srd-host pair` and answers yes. */
    pairingLink(permissions: string): Promise<string> {
      const child = start("srd-host", "pair", permissions);
      let output = "";
      return new Promise((done) =>
        child.stdout!.on("data", (data: Buffer) => {
          output += data.toString();
          const link = /srd:\/\/\S+/.exec(output);
          if (link && output.includes("Do not share")) done(link[0]);
          if (output.includes("[y/N]")) child.stdin!.write("y\n");
        }),
      );
    },
    stop() {
      for (const child of children) child.kill();
      rmSync(folder, { recursive: true, force: true, maxRetries: 10 });
    },
  };
}
