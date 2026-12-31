/**
 * Turns touches into pointer actions. No React here, so tests can drive it.
 *
 * Trackpad mode: move with one finger, tap to click, tap with two fingers to
 * right-click, hold and then move to drag.
 * Touch mode: tap where you want to click, move to drag, hold to right-click.
 * Both: two fingers scroll, or zoom when they move apart.
 */
import type { Button } from "@srd/client";

export type Mode = "trackpad" | "touch";

export interface Touch {
  id: string;
  x: number;
  y: number;
}

export interface Actions {
  /** Moves by a distance in screen points. */
  moveBy(dx: number, dy: number): void;
  /** Jumps to a point in the view. */
  moveTo(x: number, y: number): void;
  button(button: Button, down: boolean): void;
  scroll(dx: number, dy: number): void;
  zoom(factor: number, x: number, y: number): void;
  /** The finger was held long enough. For a small vibration. */
  held(): void;
}

const TAP_TIME = 250;
const HOLD_TIME = 450;
/** Fingers always move a little, even in a tap. */
const SLOP = 8;
const PINCH_SLOP = 24;

type State = "idle" | "undecided" | "moving" | "dragging" | "scrolling" | "zooming" | "done";

export class Gestures {
  mode: Mode = "trackpad";
  #state: State = "idle";
  #start: Touch[] = [];
  #last: Touch[] = [];
  #startedAt = 0;
  #most = 0;
  #timer: ReturnType<typeof setTimeout> | undefined;

  constructor(readonly actions: Actions) {}

  begin(touches: Touch[], now: number): void {
    clearTimeout(this.#timer);
    if (this.#state === "idle") {
      this.#startedAt = now;
      this.#most = 0;
      this.#state = "undecided";
    } else if (this.#state === "moving" && touches.length > 1) {
      this.#state = "undecided";
    }
    this.#most = Math.max(this.#most, touches.length);
    this.#start = touches;
    this.#last = touches;
    if (this.#state === "undecided" && touches.length === 1) {
      this.#timer = setTimeout(() => this.#hold(), HOLD_TIME);
    }
  }

  #hold(): void {
    this.actions.held();
    if (this.mode === "touch") {
      this.actions.moveTo(this.#start[0]!.x, this.#start[0]!.y);
      this.#click("right");
      this.#state = "done";
    } else {
      this.actions.button("left", true);
      this.#state = "dragging";
    }
  }

  move(touches: Touch[]): void {
    const first = touches[0];
    if (!first || touches.length !== this.#last.length) return;
    const [center, before, origin] = [middle(touches), middle(this.#last), middle(this.#start)];
    const far = Math.hypot(center.x - origin.x, center.y - origin.y) > SLOP;

    if (this.#state === "undecided") {
      if (touches.length === 1) {
        if (!far) return;
        clearTimeout(this.#timer);
        if (this.mode === "touch") {
          this.actions.moveTo(origin.x, origin.y);
          this.actions.button("left", true);
          this.#state = "dragging";
        } else {
          this.#state = "moving";
        }
      } else if (Math.abs(spread(touches) - spread(this.#start)) > PINCH_SLOP) {
        this.#state = "zooming";
      } else if (far) {
        this.#state = "scrolling";
      } else return;
    }

    const [dx, dy] = [center.x - before.x, center.y - before.y];
    if (this.#state === "moving" || this.#state === "dragging") {
      if (this.mode === "touch") this.actions.moveTo(center.x, center.y);
      else this.actions.moveBy(dx, dy);
    } else if (this.#state === "scrolling") {
      // The content follows the fingers.
      this.actions.scroll(-dx, -dy);
    } else if (this.#state === "zooming") {
      const factor = spread(touches) / Math.max(1, spread(this.#last));
      this.actions.zoom(factor, center.x, center.y);
    }
    this.#last = touches;
  }

  /** `left` are the touches that remain. */
  end(left: Touch[], now: number): void {
    clearTimeout(this.#timer);
    if (left.length > 0) {
      this.#last = left;
      this.#start = left;
      // Lifting one of two fingers must not become a pointer movement.
      if (this.#state === "scrolling" || this.#state === "zooming") this.#state = "done";
      return;
    }
    if (this.#state === "dragging") this.actions.button("left", false);
    else if (this.#state === "undecided" && now - this.#startedAt < TAP_TIME * this.#most) {
      if (this.mode === "touch") this.actions.moveTo(this.#start[0]!.x, this.#start[0]!.y);
      this.#click(this.#most === 1 ? "left" : this.#most === 2 ? "right" : "middle");
    }
    this.#state = "idle";
  }

  cancel(): void {
    clearTimeout(this.#timer);
    if (this.#state === "dragging") this.actions.button("left", false);
    this.#state = "idle";
  }

  #click(button: Button): void {
    this.actions.button(button, true);
    this.actions.button(button, false);
  }
}

const middle = (touches: Touch[]) => ({
  x: touches.reduce((sum, t) => sum + t.x, 0) / touches.length,
  y: touches.reduce((sum, t) => sum + t.y, 0) / touches.length,
});

const spread = ([a, b]: Touch[]) => (a && b ? Math.hypot(a.x - b.x, a.y - b.y) : 0);
