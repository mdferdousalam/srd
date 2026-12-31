import {
  usage,
  type Client,
  type Host,
  type HostInfo,
  type Session,
  type Status,
} from "@srd/client";
import * as Clipboard from "expo-clipboard";
import { useKeepAwake } from "expo-keep-awake";
import { useEffect, useMemo, useRef, useState, type ComponentRef } from "react";
import {
  KeyboardAvoidingView,
  ScrollView,
  StyleSheet,
  TextInput,
  Vibration,
  View,
  type GestureResponderEvent,
} from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { RTCView } from "react-native-webrtc";
import { Gestures, type Mode, type Touch } from "./gestures.ts";
import { FILLER, press, typed, type Modifier } from "./typing.ts";
import { Button, color, Label } from "./ui.tsx";
import { drawn, FIT, follow, toRemote, toView, zoomAt, type Size } from "./view.ts";

const STATUS: Record<Status, string> = {
  connecting: "Connecting…",
  connected: "",
  reconnecting: "Connection lost. Trying again…",
  ended: "Ended",
};
/** Points of finger movement for one scroll step. */
const SCROLL_STEP = 14;
const KEYS: [string, string][] = [
  ["Esc", "Escape"],
  ["Tab", "Tab"],
  ["←", "ArrowLeft"],
  ["↓", "ArrowDown"],
  ["↑", "ArrowUp"],
  ["→", "ArrowRight"],
  ["Del", "Delete"],
  ["Home", "Home"],
  ["End", "End"],
  ["PgUp", "PageUp"],
  ["PgDn", "PageDown"],
];

interface Props {
  client: Client;
  host: Host;
  onEnd: (message?: string) => void;
}

export function Remote({ client, host, onEnd }: Props) {
  useKeepAwake();
  const insets = useSafeAreaInsets();
  const session = useRef<Session>(undefined);
  const [status, setStatus] = useState<Status>("connecting");
  const [info, setInfo] = useState<HostInfo>();
  const [url, setUrl] = useState("");
  const [note, setNote] = useState("");
  const [mode, setMode] = useState<Mode>("trackpad");
  const [box, setBox] = useState<Size>({ width: 1, height: 1 });
  const [view, setView] = useState(FIT);
  const [pointer, setPointer] = useState({ x: 0.5, y: 0.5 });
  const [modifiers, setModifiers] = useState<ReadonlySet<Modifier>>(new Set());
  const [typing, setTyping] = useState(FILLER);
  const field = useRef<ComponentRef<typeof TextInput>>(null);

  useEffect(() => {
    const current = client.openSession(host, { video: true });
    session.current = current;
    const stops = [
      current.on("status", (next) => {
        setStatus(next);
        if (next === "ended") onEnd(current.message);
      }),
      current.on("info", setInfo),
      current.on("stream", (stream) => setUrl((stream as unknown as { toURL(): string }).toURL())),
      current.on("clipboard", (text) => void Clipboard.setStringAsync(text)),
      current.on("inputBlocked", () =>
        setNote(
          "That computer blocks mouse and keyboard. Allow SRD in its accessibility settings.",
        ),
      ),
    ];
    return () => {
      stops.forEach((stop) => stop());
      current.close();
    };
    // `onEnd` only changes the screen, so an old copy works too.
  }, [client, host]);

  const display = info?.displays.find((d) => d.id === info.display);
  const video: Size = display ?? { width: 16, height: 9 };
  const control = info?.permissions.control === true;

  // Touch handlers run many times between renders, so they read the newest values here.
  const now = useRef({ view, pointer, box, video, control });
  now.current = { ...now.current, box, video, control };

  const gestures = useMemo(() => {
    const move = (x: number, y: number) => {
      const s = now.current;
      s.pointer = { x: Math.min(1, Math.max(0, x)), y: Math.min(1, Math.max(0, y)) };
      if (gestures.mode === "trackpad") {
        s.view = follow(s.view, s.box, s.video, s.pointer.x, s.pointer.y);
        setView(s.view);
      }
      setPointer(s.pointer);
      if (s.control) session.current?.pointer(s.pointer.x, s.pointer.y);
    };
    const gestures: Gestures = new Gestures({
      moveBy(dx, dy) {
        const { pointer: p, view: v, box: b, video: d } = now.current;
        const size = drawn(v, b, d);
        // Fast movements go further, so one swipe can cross the screen.
        const speed = 1 + Math.min(2, Math.hypot(dx, dy) / 12);
        move(p.x + (dx * speed) / size.width, p.y + (dy * speed) / size.height);
      },
      moveTo(x, y) {
        const { view: v, box: b, video: d } = now.current;
        const point = toRemote(v, b, d, x, y);
        move(point.x, point.y);
      },
      button(button, down) {
        const { pointer: p, control: ok } = now.current;
        if (ok) session.current?.button(button, down, p.x, p.y);
      },
      scroll(dx, dy) {
        if (!now.current.control) return;
        session.current?.input({ type: "scroll", dx: dx / SCROLL_STEP, dy: dy / SCROLL_STEP });
      },
      zoom(factor, x, y) {
        const s = now.current;
        s.view = zoomAt(s.view, s.box, s.video, factor, x, y);
        setView(s.view);
      },
      held: () => Vibration.vibrate(10),
    });
    return gestures;
  }, []);
  gestures.mode = mode;
  useEffect(() => () => gestures.cancel(), [gestures]);

  const touches = (event: GestureResponderEvent): Touch[] => {
    // Coordinates relative to the surface, whichever child was touched.
    const { nativeEvent: e } = event;
    return e.touches.map((t) => ({
      id: String(t.identifier),
      x: t.pageX - origin.current.x,
      y: t.pageY - origin.current.y,
    }));
  };
  const surface = useRef<ComponentRef<typeof View>>(null);
  const origin = useRef({ x: 0, y: 0 });

  function send(events: ReturnType<typeof press>) {
    events.forEach((event) => session.current?.input(event));
    // As on a phone keyboard, a modifier applies to one key.
    if (modifiers.size > 0) setModifiers(new Set());
  }

  function toggle(modifier: Modifier) {
    const next = new Set(modifiers);
    if (!next.delete(modifier)) next.add(modifier);
    setModifiers(next);
  }

  const size = drawn(view, box, video);
  const corner = toView(view, box, video, 0, 0);
  const cursor = toView(view, box, video, pointer.x, pointer.y);
  const mac = info?.os === "macos";
  const text = note || STATUS[status] || (info && !control ? "View only" : "");
  return (
    <KeyboardAvoidingView
      style={{ flex: 1 }}
      behavior="padding"
      // Its own position does not include the area around the notch.
      keyboardVerticalOffset={insets.top}
    >
      <View
        ref={surface}
        testID="screen"
        accessibilityLabel="Remote screen"
        style={styles.surface}
        onLayout={({ nativeEvent: { layout } }) => {
          setBox({ width: layout.width, height: layout.height });
          surface.current?.measureInWindow((x, y) => (origin.current = { x, y }));
        }}
        onTouchStart={(event) => gestures.begin(touches(event), Date.now())}
        onTouchMove={(event) => gestures.move(touches(event))}
        onTouchEnd={(event) => gestures.end(touches(event), Date.now())}
        onTouchCancel={() => gestures.cancel()}
      >
        {url ? (
          <RTCView
            streamURL={url}
            objectFit="contain"
            style={{ position: "absolute", left: corner.x, top: corner.y, ...size }}
          />
        ) : null}
        {/* A Mac's picture already contains its pointer. */}
        {control && !mac && mode === "trackpad" && (
          <View pointerEvents="none" style={[styles.cursor, { left: cursor.x, top: cursor.y }]} />
        )}
        {text ? (
          <View pointerEvents="none" style={styles.note}>
            <Label>{text}</Label>
          </View>
        ) : null}
      </View>
      {control && (
        <TextInput
          ref={field}
          accessibilityLabel="Type on the computer"
          style={styles.field}
          value={typing}
          multiline
          autoCapitalize="none"
          autoCorrect={false}
          autoComplete="off"
          spellCheck={false}
          onChangeText={(next) => {
            send(typed(typing, next, modifiers));
            // Starting over too often would confuse keyboards that compose text.
            setTyping(next.length < 4 || next.length > 200 ? FILLER : next);
          }}
        />
      )}
      <ScrollView
        horizontal
        style={styles.bar}
        contentContainerStyle={styles.keys}
        keyboardShouldPersistTaps="always"
        showsHorizontalScrollIndicator={false}
      >
        <Button small title="Close" kind="danger" onPress={() => onEnd()} />
        {control && (
          <>
            <Button
              small
              title="Keyboard"
              onPress={() =>
                field.current?.isFocused() ? field.current.blur() : field.current?.focus()
              }
            />
            <Button
              small
              title={mode === "trackpad" ? "Trackpad" : "Touch"}
              onPress={() => setMode(mode === "trackpad" ? "touch" : "trackpad")}
            />
          </>
        )}
        {view.zoom > 1 && (
          <Button
            small
            title="Fit"
            onPress={() => {
              now.current.view = FIT;
              setView(FIT);
            }}
          />
        )}
        {info && info.displays.length > 1 && (
          <Button
            small
            title="Next display"
            onPress={() => {
              const i = info.displays.findIndex((d) => d.id === info.display);
              session.current?.selectDisplay(info.displays[(i + 1) % info.displays.length]!.id);
            }}
          />
        )}
        {control && (
          <>
            {(
              [
                ["Ctrl", "ControlLeft"],
                [mac ? "Option" : "Alt", "AltLeft"],
                ["Shift", "ShiftLeft"],
                [mac ? "Cmd" : "Win", "MetaLeft"],
              ] as const
            ).map(([title, modifier]) => (
              <Button
                key={modifier}
                small
                title={title}
                selected={modifiers.has(modifier)}
                onPress={() => toggle(modifier)}
              />
            ))}
            {KEYS.map(([title, code]) => (
              <Button
                key={code}
                small
                title={title}
                onPress={() => send(press(usage(code)!, modifiers))}
              />
            ))}
          </>
        )}
        {info?.permissions.clipboard && (
          <Button
            small
            title="Send copied text"
            onPress={async () => session.current?.sendClipboard(await Clipboard.getStringAsync())}
          />
        )}
      </ScrollView>
    </KeyboardAvoidingView>
  );
}

const styles = StyleSheet.create({
  surface: { flex: 1, overflow: "hidden", backgroundColor: "#000" },
  cursor: {
    position: "absolute",
    width: 14,
    height: 14,
    marginLeft: -7,
    marginTop: -7,
    borderRadius: 7,
    borderWidth: 2,
    borderColor: "#fff",
    backgroundColor: "#0008",
  },
  note: {
    position: "absolute",
    top: 12,
    alignSelf: "center",
    maxWidth: "90%",
    paddingHorizontal: 14,
    paddingVertical: 8,
    borderRadius: 8,
    backgroundColor: "#000a",
  },
  // Must exist on screen to receive text, but has nothing to show.
  field: { position: "absolute", left: 0, bottom: 0, width: 1, height: 1, opacity: 0.01 },
  bar: { flexGrow: 0, backgroundColor: color.back },
  keys: { gap: 6, padding: 6 },
});
