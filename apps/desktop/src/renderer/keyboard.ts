import { usage, type InputEvent } from "@srd/client";

const CONTROL = 0xe0;
const META = 0xe3;
/** Distance from a left modifier to the same one on the right. */
const RIGHT = 4;

export interface KeyLike {
  code: string;
  metaKey: boolean;
}

/** Turns key events of this computer into key events for the remote one. */
export class Keyboard {
  readonly #held = new Map<string, number>();

  constructor(
    readonly send: (event: InputEvent) => void,
    /** This computer is a Mac. */
    readonly onMac: boolean,
    /** Swap Cmd and Ctrl, so that shortcuts match between Mac and others. */
    public swap: boolean,
  ) {}

  down({ code, metaKey }: KeyLike): void {
    const key = this.#translate(code);
    if (key === undefined) return;
    this.#held.set(code, key);
    this.send({ type: "key", usage: key, down: true });
    // macOS never reports the release of a key pressed together with Cmd.
    if (this.onMac && metaKey && !code.startsWith("Meta")) this.up({ code, metaKey });
  }

  up({ code }: KeyLike): void {
    // Uses the key that went down, in case `swap` changed in between.
    const key = this.#held.get(code);
    if (key === undefined) return;
    this.#held.delete(code);
    this.send({ type: "key", usage: key, down: false });
  }

  releaseAll(): void {
    this.#held.clear();
    this.send({ type: "release_all" });
  }

  #translate(code: string): number | undefined {
    const key = usage(code);
    if (!this.swap || key === undefined) return key;
    if (key === CONTROL || key === CONTROL + RIGHT) return key - CONTROL + META;
    if (key === META || key === META + RIGHT) return key - META + CONTROL;
    return key;
  }
}
