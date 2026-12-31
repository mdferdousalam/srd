/**
 * Collects the licence texts of everything that ships in our programs.
 * Usage: node scripts/third-party.mjs desktop|mobile > THIRD_PARTY.txt
 */
import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync, realpathSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const found = new Map();

function add(name, version, licence, folder) {
  const key = `${name} ${version}`;
  if (found.has(key)) return false;
  const texts = readdirSync(folder)
    .filter((f) => /^(licen[cs]e|copying|notice|unlicense)/i.test(f))
    .map((f) => {
      try {
        return readFileSync(join(folder, f), "utf8").trim();
      } catch {
        return ""; // A folder named "licenses".
      }
    });
  found.set(key, { licence, text: texts.filter(Boolean).join("\n\n") });
  return true;
}

function addPackage(folder) {
  const info = JSON.parse(readFileSync(join(folder, "package.json"), "utf8"));
  if (!info.private && !add(info.name, info.version, info.license, folder)) return;
  for (const name of Object.keys({ ...info.dependencies, ...info.optionalDependencies })) {
    const paths = createRequire(join(folder, "x.js")).resolve.paths(name) ?? [];
    for (const path of paths) {
      try {
        const next = dirname(realpathSync(join(path, name, "package.json")));
        addPackage(next);
        break;
      } catch (error) {
        if (error.code !== "ENOENT") throw error;
      }
    }
  }
}

if (process.argv[2] === "desktop") {
  // Counts every crate for every system; a few are not in each build.
  const args = ["metadata", "--format-version=1", "--locked"];
  const json = execFileSync("cargo", args, { cwd: root, maxBuffer: 2 ** 28 });
  for (const p of JSON.parse(json).packages) {
    if (p.source) add(p.name, p.version, p.license, dirname(p.manifest_path));
  }
  const modules = join(root, "apps/desktop/node_modules");
  for (const name of ["react", "react-dom", "uqr", "@srd/client"]) {
    addPackage(realpathSync(join(modules, name)));
  }
} else {
  addPackage(join(root, "apps/mobile"));
}

const line = "=".repeat(72);
console.log("SRD includes the following third-party software.\n");
for (const [name, { licence, text }] of [...found].sort(([a], [b]) => a.localeCompare(b))) {
  console.log(
    `${line}\n${name} — ${licence ?? "see text"}\n${line}\n${text || "(No licence file included.)"}\n`,
  );
}
