import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import electron from "electron";
import { _electron, type ElectronApplication, type Page } from "playwright-core";

const pictures = process.env.SRD_SCREENSHOTS;

export interface Running {
  app: ElectronApplication;
  page: Page;
  picture: (name: string, page?: Page) => Promise<void>;
}

/** Unix socket paths must stay short, so this does not use the long default on macOS. */
export const profile = () =>
  mkdtempSync(join(process.platform === "win32" ? tmpdir() : "/tmp", "srd-app-"));

export const remove = (folder: string) =>
  rmSync(folder, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });

export async function launch(folder: string): Promise<Running> {
  const app = await _electron.launch({
    executablePath: electron as unknown as string,
    args: [
      join(import.meta.dirname, ".."),
      `--user-data-dir=${folder}`,
      // Keeps the test away from the real keychain.
      "--use-mock-keychain",
      "--password-store=basic",
      ...(process.env.CI ? ["--no-sandbox"] : []),
    ],
    env: { ...(process.env as Record<string, string>), SRD_TEST_PATTERN: "1" },
  });
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  return {
    app,
    page,
    async picture(name, target = page) {
      if (pictures) await target.screenshot({ path: join(pictures, `${name}.png`) });
    },
  };
}
