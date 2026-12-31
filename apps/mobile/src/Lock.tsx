import {
  authenticateAsync,
  getEnrolledLevelAsync,
  SecurityLevel,
} from "expo-local-authentication";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { AppState, StyleSheet, View } from "react-native";
import { Button, color, Label } from "./ui.tsx";

/** Switching to another app for a moment does not lock. */
const LOCK_AFTER = 60_000;

/** Asks for the phone's own lock (face, finger or code) before showing anything. */
export function Lock({ children }: { children: ReactNode }) {
  const [state, setState] = useState<"checking" | "locked" | "open">("checking");
  const [covered, setCovered] = useState(false);
  const leftAt = useRef<number>(undefined);
  const asking = useRef(false);

  const unlock = useCallback(async () => {
    if (asking.current) return;
    asking.current = true;
    try {
      // A phone without a lock has nothing to ask for.
      const secure = (await getEnrolledLevelAsync()) !== SecurityLevel.NONE;
      const ok = !secure || (await authenticateAsync({ promptMessage: "Open SRD" })).success;
      setState(ok ? "open" : "locked");
    } finally {
      asking.current = false;
    }
  }, []);

  useEffect(() => {
    void unlock();
    const subscription = AppState.addEventListener("change", (next) => {
      if (next === "active") {
        setCovered(false);
        if (leftAt.current !== undefined && Date.now() - leftAt.current > LOCK_AFTER) {
          setState("locked");
          void unlock();
        }
        leftAt.current = undefined;
      } else {
        // Hides the remote screen in the list of recent apps.
        setCovered(true);
        if (next === "background") leftAt.current ??= Date.now();
      }
    });
    return () => subscription.remove();
  }, [unlock]);

  // The content stays mounted, so that a session survives a short lock.
  const opened = useRef(false);
  opened.current ||= state === "open";
  return (
    <View style={{ flex: 1 }}>
      {opened.current && children}
      {(state !== "open" || covered) && (
        <View style={styles.cover}>
          {state === "locked" && (
            <>
              <Label kind="title">SRD is locked</Label>
              <Button title="Unlock" kind="primary" onPress={() => void unlock()} />
            </>
          )}
        </View>
      )}
    </View>
  );
}

const styles = StyleSheet.create({
  cover: {
    ...StyleSheet.absoluteFill,
    backgroundColor: color.back,
    alignItems: "center",
    justifyContent: "center",
    gap: 20,
  },
});
