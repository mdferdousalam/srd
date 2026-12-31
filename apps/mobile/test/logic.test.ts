import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { Gestures, type Mode } from "../src/gestures.ts";
import { FILLER, typed } from "../src/typing.ts";
import { drawn, FIT, follow, settle, toRemote, toView, zoomAt } from "../src/view.ts";

beforeEach(() => void vi.useFakeTimers());
afterEach(() => void vi.useRealTimers());

function setup(mode: Mode) {
  const log: string[] = [];
  const g = new Gestures({
    moveBy: (x, y) => log.push(`by ${x} ${y}`),
    moveTo: (x, y) => log.push(`to ${x} ${y}`),
    button: (b, down) => log.push(`${b} ${down ? "down" : "up"}`),
    scroll: (x, y) => log.push(`scroll ${x} ${y}`),
    zoom: (f) => log.push(`zoom ${f.toFixed(2)}`),
    held: () => {},
  });
  g.mode = mode;
  return { log, g };
}
const at = (...points: [number, number][]) => points.map(([x, y], i) => ({ id: String(i), x, y }));

test("trackpad: tap clicks, two fingers right-click", () => {
  const { log, g } = setup("trackpad");
  g.begin(at([50, 50]), 0);
  g.move(at([53, 52]));
  g.end([], 100);
  g.begin(at([50, 50]), 1000);
  g.begin(at([50, 50], [90, 50]), 1030);
  g.end(at([50, 50]), 1100);
  g.end([], 1120);
  expect(log).toEqual(["left down", "left up", "right down", "right up"]);
});

test("trackpad: moving never clicks, holding first drags", () => {
  const { log, g } = setup("trackpad");
  g.begin(at([0, 0]), 0);
  g.move(at([20, 0]));
  g.end([], 100);
  expect(log.splice(0)).toEqual(["by 20 0"]);
  g.begin(at([0, 0]), 1000);
  vi.advanceTimersByTime(500);
  g.move(at([5, 0]));
  g.end([], 1600);
  expect(log).toEqual(["left down", "by 5 0", "left up"]);
});

test("touch: tap clicks there, moving drags, holding right-clicks", () => {
  const { log, g } = setup("touch");
  g.begin(at([7, 8]), 0);
  g.end([], 50);
  expect(log.splice(0)).toEqual(["to 7 8", "left down", "left up"]);
  g.begin(at([10, 10]), 0);
  g.move(at([40, 10]));
  g.end([], 500);
  expect(log.splice(0)).toEqual(["to 10 10", "left down", "to 40 10", "left up"]);
  g.begin(at([1, 2]), 0);
  vi.advanceTimersByTime(500);
  g.end([], 600);
  expect(log).toEqual(["to 1 2", "right down", "right up"]);
});

test("two fingers scroll or zoom, and lifting one does nothing", () => {
  const { log, g } = setup("trackpad");
  g.begin(at([0, 0], [100, 0]), 0);
  g.move(at([0, 20], [100, 20]));
  g.end(at([0, 20]), 300);
  g.move(at([40, 40]));
  g.end([], 400);
  expect(log.splice(0)).toEqual(["scroll 0 -20"]);
  g.begin(at([0, 0], [100, 0]), 1000);
  g.move(at([-50, 0], [150, 0]));
  g.end([], 1300);
  expect(log).toEqual(["zoom 2.00"]);
});

test("an interrupted drag releases the button", () => {
  const { log, g } = setup("touch");
  g.begin(at([0, 0]), 0);
  g.move(at([30, 0]));
  g.cancel();
  expect(log.at(-1)).toBe("left up");
});

const box = { width: 400, height: 800 };
const video = { width: 1600, height: 900 };

test("view and remote points convert both ways", () => {
  const view = settle({ zoom: 3, x: 0.4, y: 0.3 }, box, video);
  const point = toRemote(view, box, video, 120, 390);
  const back = toView(view, box, video, point.x, point.y);
  expect(back.x).toBeCloseTo(120);
  expect(back.y).toBeCloseTo(390);
  // Touching the black area gives the nearest edge.
  expect(toRemote(FIT, box, video, 200, 10).y).toBe(0);
});

test("zoom keeps the point under the fingers and stops at its limits", () => {
  const before = toRemote(FIT, box, video, 150, 400);
  const view = zoomAt(FIT, box, video, 4, 150, 400);
  const after = toRemote(view, box, video, 150, 400);
  expect(after.x).toBeCloseTo(before.x);
  expect(after.y).toBeCloseTo(before.y);
  expect(zoomAt(view, box, video, 0.01, 0, 0)).toEqual(FIT);
  expect(drawn(zoomAt(view, box, video, 100, 0, 0), box, video).width).toBeCloseTo(2400);
});

test("the view follows the pointer", () => {
  const view = zoomAt(FIT, box, video, 4, 200, 400);
  const next = follow(view, box, video, 0.9, 0.5);
  const at = toView(next, box, video, 0.9, 0.5);
  expect(at.x).toBeLessThanOrEqual(340.001);
  expect(follow(next, box, video, 0.9, 0.5)).toBe(next);
});

const show = (events: ReturnType<typeof typed>) =>
  events.map((e) =>
    e.type === "text"
      ? e.text
      : e.type === "key"
        ? `${e.usage.toString(16)}${e.down ? "+" : "-"}`
        : e.type,
  );
const none = new Set<never>();

test("typing sends text, Backspace and Enter", () => {
  expect(show(typed(FILLER, `${FILLER}hé😀`, none))).toEqual(["hé😀"]);
  expect(show(typed(`${FILLER}ab`, `${FILLER}a`, none))).toEqual(["2a+", "2a-"]);
  expect(show(typed(FILLER, `${FILLER}a\nb`, none))).toEqual(["a", "28+", "28-", "b"]);
  // Autocorrect replaces the end of a word.
  expect(show(typed(`${FILLER}teh`, `${FILLER}the`, none))).toEqual([
    "2a+",
    "2a-",
    "2a+",
    "2a-",
    "he",
  ]);
});

test("Ctrl+C is sent as keys, not as text", () => {
  expect(show(typed(FILLER, `${FILLER}c`, new Set(["ControlLeft"])))).toEqual([
    "e0+",
    "6+",
    "6-",
    "e0-",
  ]);
});
