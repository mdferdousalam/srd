/** One copy of the app shares its computer, and another controls it. */
import { afterAll, beforeAll, expect, test } from "vitest";
import { startWorld } from "../../../packages/client/test/world.ts";
import { launch, profile, remove, type Running } from "./launch.ts";

const folders = [profile(), profile()];
let world: Awaited<ReturnType<typeof startWorld>>;
let sharer: Running;
let viewer: Running;

beforeAll(async () => {
  world = await startWorld({ host: false });
  [sharer, viewer] = (await Promise.all(folders.map(launch))) as [Running, Running];
}, 60_000);

afterAll(async () => {
  await Promise.all([sharer?.app.close(), viewer?.app.close()]);
  world?.stop();
  folders.forEach(remove);
});

test(
  "sets up sharing, asks before pairing and shows who is connected",
  { timeout: 90_000 },
  async () => {
    const here = sharer.page;
    const there = viewer.page;

    await here.getByRole("button", { name: "Set up sharing" }).click();
    await here.getByLabel("Server").fill(world.address);
    await here.getByLabel("Code").fill("AAAAAAAAAAAAAAAAAAAAAA");
    await here.getByLabel("Name of this computer").fill("Studio");
    await here.getByRole("button", { name: "Share this computer" }).click();
    await here.getByText("not registered with the server").waitFor();
    await here.getByLabel("Code").fill(world.enrol());
    await here.getByRole("button", { name: "Share this computer" }).click();
    await here.getByText("Available as “Studio”").waitFor();

    await here.getByRole("button", { name: "Pair a device" }).click();
    const link = await here.getByLabel("Link for the other device").inputValue();
    await sharer.picture("pairing");
    await there.getByRole("button", { name: "Add computer" }).click();
    await there.getByLabel("Pairing link").fill(link);
    await there.getByRole("button", { name: "Pair", exact: true }).click();

    const dialog = here.getByRole("dialog");
    await dialog.waitFor();
    const code = (await dialog.getByText(/^\d{3} \d{3}$/).textContent())!;
  await there.getByText(code).waitFor();
  await sharer.picture("decide");
    await dialog.getByLabel("Use mouse and keyboard").uncheck();
    await dialog.getByRole("button", { name: "Allow" }).click();
    await here.getByText(/^Paired with/).waitFor();

    const banner = sharer.app.waitForEvent("window");
    await there.getByRole("button", { name: "Connect", exact: true }).click();
    await there.getByText("View only").waitFor();
    const shown = await banner;
    await shown.getByText("is connected").waitFor();
    await sharer.picture("banner", shown);

    // A change on this computer reaches the running session.
    await here.getByLabel("Use mouse and keyboard").check();
    await there.getByText("View only").waitFor({ state: "detached" });

    await shown.getByRole("button", { name: "Disconnect" }).click();
    await there.getByText("The computer ended the session.").waitFor();
    await expect.poll(() => sharer.app.windows().length).toBe(1);

    await here.getByLabel("Let my paired devices use this computer").click();
    await there.getByText("Offline").waitFor();
  },
);
