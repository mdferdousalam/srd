import { usage, type InputEvent } from "@srd/client";

/**
 * Phone keyboards report text, not keys. A hidden field always holds this, so
 * that Backspace has something to delete.
 */
export const FILLER = "........";
const BACKSPACE = usage("Backspace")!;
const ENTER = usage("Enter")!;

export type Modifier = "ControlLeft" | "AltLeft" | "ShiftLeft" | "MetaLeft";

export function press(key: number, modifiers: Iterable<Modifier> = []): InputEvent[] {
  const held = [...modifiers].map((m) => usage(m)!);
  const event = (k: number, down: boolean): InputEvent => ({ type: "key", usage: k, down });
  return [
    ...held.map((k) => event(k, true)),
    event(key, true),
    event(key, false),
    ...held.reverse().map((k) => event(k, false)),
  ];
}

const SYMBOLS: Record<string, string> = {
  " ": "Space",
  "-": "Minus",
  "=": "Equal",
  "[": "BracketLeft",
  "]": "BracketRight",
  "\\": "Backslash",
  ";": "Semicolon",
  "'": "Quote",
  "`": "Backquote",
  ",": "Comma",
  ".": "Period",
  "/": "Slash",
};

/** The key for a character on a US keyboard, needed for shortcuts such as Ctrl+C. */
function keyFor(character: string): number | undefined {
  const upper = character.toUpperCase();
  return usage(
    SYMBOLS[character] ?? (/[0-9]/.test(character) ? `Digit${character}` : `Key${upper}`),
  );
}

/** What to send when the hidden field changes from `before` to `after`. */
export function typed(
  before: string,
  after: string,
  modifiers: ReadonlySet<Modifier>,
): InputEvent[] {
  let same = 0;
  while (same < before.length && before[same] === after[same]) same++;
  const events: InputEvent[] = [];
  // Counts characters as people see them, so that one emoji is one Backspace.
  for (const _ of before.slice(same)) events.push(...press(BACKSPACE, modifiers));

  let text = "";
  const flush = () => {
    if (text) events.push({ type: "text", text });
    text = "";
  };
  for (const character of after.slice(same)) {
    const key = character === "\n" ? ENTER : modifiers.size > 0 ? keyFor(character) : undefined;
    if (key === undefined) {
      text += character;
    } else {
      flush();
      events.push(...press(key, modifiers));
    }
  }
  flush();
  return events;
}
