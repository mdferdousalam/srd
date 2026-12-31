/** Needs `cargo build -p srd-server -p srd-host` first. */
import { afterAll, beforeAll, expect, test } from "vitest";
import { Client } from "../src/client.ts";
import { signOffer } from "../src/crypto.ts";
import { ServerConnection } from "../src/server.ts";
import { startWorld } from "./world.ts";

let world: Awaited<ReturnType<typeof startWorld>>;
beforeAll(async () => void (world = await startWorld()), 30_000);
afterAll(() => world?.stop());

const memory = () => {
  let value: string | null = null;
  return { load: async () => value, save: async (v: string) => void (value = v) };
};

test("pairs with the real host, which accepts our signatures", { timeout: 30_000 }, async () => {
  const storage = memory();
  const client = await Client.open(storage, "Test phone");
  const host = await client.pair(await world.pairingLink("view"));
  expect(host.name).toBe("Desk");
  expect(host.permissions).toMatchObject({ view: true, control: false });
  expect(world.host("status")).toContain("Test phone  (view)");
  client.close();

  // Everything needed is in storage, and no token is needed any more.
  const again = await Client.open(storage, "Test phone");
  expect(again.hosts).toEqual([host]);
  const server = new ServerConnection(host.server, again.me, [host.id]);
  await server.ready();
  const refusal = (sdp: string, signed = sdp) =>
    new Promise<string>((done) => {
      const offer = signOffer(again.me, host.id, signed, Math.floor(Date.now() / 1000));
      const stop = server.on("signal", ({ body }) => {
        if (body.kind !== "end") return;
        stop();
        done(body.reason);
      });
      server.signal(host.id, { kind: "offer", ...offer, sdp });
    });
  // "failed" means the signature was right and only the SDP was nonsense.
  expect(await refusal("nonsense")).toBe("failed");
  expect(await refusal("changed", "original")).toBe("not_allowed");
  server.close();
  again.close();
});
