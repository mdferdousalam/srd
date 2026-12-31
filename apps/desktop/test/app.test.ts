/** The real app against the real server and host. Needs a cargo build first. */
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import electron from "electron";
import { _electron, type ElectronApplication, type Page } from "playwright-core";
import { afterAll, beforeAll, expect, test } from "vitest";
import { startWorld } from "../../../packages/client/test/world.ts";

const profile = mkdtempSync(join(tmpdir(), "srd-app-"));
const pictures = process.env.SRD_SCREENSHOTS;
let world: Awaited<ReturnType<typeof startWorld>>;
let app: ElectronApplication;
let page: Page;

const picture = async (name: string) => {
  if (pictures) await page.screenshot({ path: join(pictures, `${name}.png`) });
};

async function launch() {
  app = await _electron.launch({
    executablePath: electron as unknown as string,
    args: [
      join(import.meta.dirname, ".."),
      `--user-data-dir=${profile}`,
      // Keeps the test away from the real keychain.
      "--use-mock-keychain",
      "--password-store=basic",
      ...(process.env.CI ? ["--no-sandbox"] : []),
    ],
  });
  page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
}

beforeAll(async () => {
  world = await startWorld();
  await launch();
}, 60_000);

afterAll(async () => {
  await app?.close();
  world?.stop();
  rmSync(profile, { recursive: true, force: true, maxRetries: 10 });
});

test("pairs, shows the screen, sends input and manages", { timeout: 90_000 }, async () => {
  await page.getByLabel("Pairing link").fill("https://example.com");
  await page.getByRole("button", { name: "Pair" }).click();
  await page.getByText("not an SRD pairing link").waitFor();

  await page.getByLabel("Pairing link").fill(await world.pairingLink("view,control,power"));
  await page.getByRole("button", { name: "Pair" }).click();
  await page.getByText("Online").waitFor();
  await picture("home");

  // Pairings survive a restart.
  await app.close();
  await launch();
  await page.getByText("Online").waitFor();

  await page.getByRole("button", { name: "Connect" }).click();
  await page.getByTestId("status").getByText("Connected").waitFor();
  const frames = () =>
    page.locator("video").evaluate((v: HTMLVideoElement) => ({
      width: v.videoWidth,
      height: v.videoHeight,
      shown: v.getVideoPlaybackQuality().totalVideoFrames,
    }));
  await expect.poll(async () => (await frames()).shown, { timeout: 15_000 }).toBeGreaterThan(30);
  expect((await frames()).width).toBeGreaterThan(600);

  const box = (await page.getByTestId("screen").boundingBox())!;
  await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.wheel(0, 120);
  await page.keyboard.press("KeyQ");
  await expect.poll(() => world.log()).toContain("test input: button Left false");
  await expect.poll(() => world.log()).toContain("test input: scroll 0 3");
  const moves = [...world.log().matchAll(/test input: move (\d+) (\d+)/g)].at(-1)!;
  const { width, height } = await frames();
  expect(Math.abs(Number(moves[1]) - width / 2)).toBeLessThan(5);
  expect(Math.abs(Number(moves[2]) - height / 2)).toBeLessThan(5);
  // Pressed and released once each.
  await expect.poll(() => world.log().match(/test input: key \d+ (true|false)/g)?.length).toBe(2);

  await page.getByRole("button", { name: "Manage" }).click();
  await page.getByText("Memory").first().waitFor();
  await page.getByLabel("Find a process").fill("srd-host");
  await page.getByRole("cell", { name: "srd-host" }).first().waitFor();
  await page.getByRole("button", { name: "Restart" }).click();
  await page.getByRole("button", { name: "Restart now?" }).click();
  await page.getByText("disabled in test mode").waitFor();
  await picture("session");

  world.host("disconnect");
  await page.getByText("The computer ended the session.").waitFor();
});
