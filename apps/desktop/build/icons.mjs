/** Makes the PNG icons from the SVG files. Run: node build/icons.mjs */
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import electron from "electron";
import { _electron } from "playwright-core";

const here = import.meta.dirname;
const app = await _electron.launch({
  executablePath: electron,
  args: [
    join(here, ".."),
    `--user-data-dir=${mkdtempSync(join(tmpdir(), "srd-"))}`,
    "--use-mock-keychain",
    "--force-device-scale-factor=1",
  ],
});
const page = await app.firstWindow();
for (const [source, target, size] of [
  ["icon", "build/icon.png", 1024],
  ["mobile", "../mobile/assets/icon.png", 1024],
  ["android", "../mobile/assets/android-foreground.png", 1024],
  ["tray", "resources/tray.png", 16],
  ["tray", "resources/tray@2x.png", 32],
  ["tray-active", "resources/tray-active.png", 16],
  ["tray-active", "resources/tray-active@2x.png", 32],
]) {
  const svg = readFileSync(join(here, `${source}.svg`)).toString("base64");
  const png = await page.evaluate(
    async ([svg, size]) => {
      const image = new Image();
      image.src = `data:image/svg+xml;base64,${svg}`;
      await image.decode();
      const canvas = Object.assign(document.createElement("canvas"), { width: size, height: size });
      canvas.getContext("2d").drawImage(image, 0, 0, size, size);
      return canvas.toDataURL("image/png").split(",")[1];
    },
    [svg, size],
  );
  writeFileSync(join(here, "..", target), Buffer.from(png, "base64"));
}
await app.close();
