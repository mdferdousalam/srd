/** `KeyboardEvent.code` to USB HID keyboard usage. */
const usages: Record<string, number> = {};
const range = (names: string[], first: number) =>
  names.forEach((name, i) => (usages[name] = first + i));

range(
  [..."ABCDEFGHIJKLMNOPQRSTUVWXYZ"].map((c) => `Key${c}`),
  0x04,
);
range(
  [..."1234567890"].map((c) => `Digit${c}`),
  0x1e,
);
range(["Enter", "Escape", "Backspace", "Tab", "Space", "Minus", "Equal", "BracketLeft"], 0x28);
range(["BracketRight", "Backslash"], 0x30);
range(["Semicolon", "Quote", "Backquote", "Comma", "Period", "Slash", "CapsLock"], 0x33);
range(
  Array.from({ length: 12 }, (_, i) => `F${i + 1}`),
  0x3a,
);
range(["Insert", "Home", "PageUp", "Delete", "End", "PageDown"], 0x49);
range(["ArrowRight", "ArrowLeft", "ArrowDown", "ArrowUp"], 0x4f);
range(["NumpadDivide", "NumpadMultiply", "NumpadSubtract", "NumpadAdd", "NumpadEnter"], 0x54);
range(
  [..."1234567890"].map((c) => `Numpad${c}`),
  0x59,
);
range(["NumpadDecimal", "IntlBackslash", "ContextMenu"], 0x63);
range(["ControlLeft", "ShiftLeft", "AltLeft", "MetaLeft"], 0xe0);
range(["ControlRight", "ShiftRight", "AltRight", "MetaRight"], 0xe4);

export const usage = (code: string): number | undefined => usages[code];
