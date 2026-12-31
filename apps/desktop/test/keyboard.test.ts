import type { InputEvent } from "@srd/client";
import { expect, test } from "vitest";
import { Keyboard } from "../src/renderer/keyboard.ts";

function record(onMac: boolean, swap: boolean) {
  const sent: string[] = [];
  const send = (e: InputEvent) =>
    sent.push(e.type === "key" ? `${e.usage.toString(16)}${e.down ? "+" : "-"}` : e.type);
  return { sent, keys: new Keyboard(send, onMac, swap) };
}
const key = (code: string, metaKey = false) => ({ code, metaKey });

test("Cmd+C on a Mac becomes Ctrl+C, and C is not left pressed", () => {
  const { sent, keys } = record(true, true);
  keys.down(key("MetaLeft", true));
  keys.down(key("KeyC", true));
  // macOS sends no keyup for C here.
  keys.up(key("MetaLeft"));
  expect(sent).toEqual(["e0+", "6+", "6-", "e0-"]);
});

test("changing the swap while a key is held releases the right key", () => {
  const { sent, keys } = record(false, true);
  keys.down(key("ControlRight"));
  keys.swap = false;
  keys.up(key("ControlRight"));
  expect(sent).toEqual(["e7+", "e7-"]);
});

test("unknown keys and stray releases are ignored", () => {
  const { sent, keys } = record(false, false);
  keys.down(key("BrowserBack"));
  keys.up(key("KeyA"));
  keys.releaseAll();
  expect(sent).toEqual(["release_all"]);
});
