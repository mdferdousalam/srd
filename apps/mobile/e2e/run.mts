/**
 * Drives the installed app against a real server and host.
 * Usage: node e2e/run.mts [pair|all]   Needs Maestro and a running simulator or emulator.
 */
import { spawnSync } from "node:child_process";
import { mkdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { startWorld } from "../../../packages/client/test/world.ts";

const shots = resolve(process.env.SRD_SCREENSHOTS ?? "e2e-screenshots");
mkdirSync(shots, { recursive: true });
const world = await startWorld();
const port = world.address.split(":")[1]!;
let failed = false;

function maestro(flow: string, link = "") {
  const file = join(import.meta.dirname, `${flow}.yaml`);
  const args = ["test", "-e", `LINK=${link}`, "-e", `SHOTS=${shots}`, file];
  const { status } = spawnSync("maestro", args, { stdio: "inherit" });
  failed ||= status !== 0;
}

try {
  if (process.env.ANDROID) spawnSync("adb", ["reverse", `tcp:${port}`, `tcp:${port}`]);
  maestro("pair", await world.pairingLink("view,control,power"));
  if (process.argv[2] !== "pair" && !failed) {
    maestro("session");
    const log = world.log();
    for (const wanted of ["button Left true", "button Left false", 'text "h', "key 53 true"]) {
      const found = log.includes(`test input: ${wanted}`);
      console.log(found ? "ok  " : "MISSING", wanted);
      failed ||= !found;
    }
  }
} finally {
  world.stop();
}
process.exit(failed ? 1 : 0);
