import type {
  Action,
  Client,
  Host,
  HostInfo,
  PowerOp,
  Process,
  Reply,
  Session,
  Stats,
} from "@srd/client";
import { useEffect, useRef, useState } from "react";
import { Alert, FlatList, StyleSheet, TextInput, View } from "react-native";
import { Button, color, Label } from "./ui.tsx";

const POWER: [PowerOp, string][] = [
  ["lock", "Lock"],
  ["sleep", "Sleep"],
  ["restart", "Restart"],
  ["shut_down", "Shut down"],
];

function problem(reply: Reply): string {
  if (reply.kind === "not_allowed") return "That computer does not allow this.";
  return reply.kind === "failed" ? reply.message : "";
}

const size = (bytes: number) =>
  bytes >= 2 ** 30 ? `${(bytes / 2 ** 30).toFixed(1)} GB` : `${Math.round(bytes / 2 ** 20)} MB`;

interface Props {
  client: Client;
  host: Host;
  onConnect: () => void;
  onBack: (message?: string) => void;
}

/** Watches and manages a computer without streaming its screen. */
export function Computer({ client, host, onConnect, onBack }: Props) {
  const session = useRef<Session>(undefined);
  const [info, setInfo] = useState<HostInfo>();
  const [stats, setStats] = useState<Stats>();
  const [processes, setProcesses] = useState<Process[]>([]);
  const [filter, setFilter] = useState("");
  const [message, setMessage] = useState("");
  const online = client.isOnline(host);

  useEffect(() => {
    if (!online) return;
    const current = client.openSession(host, { video: false });
    session.current = current;
    current.on("info", setInfo);
    current.on("status", (status) => {
      if (status === "ended") setMessage(current.message);
    });
    let stopped = false;
    void (async () => {
      while (!stopped) {
        if (current.status === "connected") {
          const [s, p] = await Promise.all([
            current.request({ do: "stats" }),
            current.request({ do: "processes" }),
          ]);
          if (s.kind === "stats") setStats(s);
          if (p.kind === "processes") setProcesses(p.list);
        }
        await new Promise((r) => setTimeout(r, current.status === "connected" ? 3000 : 200));
      }
    })();
    return () => {
      stopped = true;
      current.close();
      session.current = undefined;
    };
  }, [client, host, online]);

  async function run(action: Action) {
    const reply = await session.current?.request(action);
    if (reply) setMessage(problem(reply) || "Done.");
  }

  function confirm(question: string, label: string, action: () => void) {
    Alert.alert(question, undefined, [
      { text: "Cancel", style: "cancel" },
      { text: label, style: "destructive", onPress: action },
    ]);
  }

  const allowed = info?.permissions ?? host.permissions;
  const shown = processes.filter((p) => p.name.toLowerCase().includes(filter.toLowerCase()));
  const header = (
    <View style={styles.header}>
      <View style={styles.row}>
        <View style={{ flex: 1 }}>
          <Label kind="title" accessibilityRole="header" numberOfLines={1}>
            {host.name}
          </Label>
          <Label kind="muted">{!online ? "Offline" : info ? "Online" : "Connecting…"}</Label>
        </View>
        <Button title="Back" kind="quiet" onPress={() => onBack()} />
      </View>
      {allowed.view && (
        <Button title="Connect to screen" kind="primary" disabled={!online} onPress={onConnect} />
      )}
      {stats && (
        <View style={{ gap: 12 }}>
          <Meter name="Processor" part={stats.cpu_percent / 100} />
          <Meter
            name="Memory"
            part={stats.memory_used / stats.memory_total}
            detail={`${size(stats.memory_used)} of ${size(stats.memory_total)}`}
          />
          <Meter
            name="Disk"
            part={stats.disk_used / stats.disk_total}
            detail={`${size(stats.disk_used)} of ${size(stats.disk_total)}`}
          />
        </View>
      )}
      {info && allowed.power && (
        <View style={styles.wrap}>
          {POWER.map(([op, label]) => (
            <Button
              key={op}
              title={label}
              onPress={() => {
                const act = () => void run({ do: "power", op });
                if (op === "lock") act();
                else confirm(`${label} “${host.name}”?`, label, act);
              }}
            />
          ))}
        </View>
      )}
      {message ? <Label>{message}</Label> : null}
      {info && (
        <TextInput
          accessibilityLabel="Find a process"
          style={styles.input}
          value={filter}
          onChangeText={setFilter}
          placeholder="Find a process"
          placeholderTextColor={color.muted}
          autoCapitalize="none"
          autoCorrect={false}
        />
      )}
    </View>
  );

  return (
    <FlatList
      style={styles.list}
      keyboardShouldPersistTaps="handled"
      data={shown}
      keyExtractor={(p) => `${p.pid}-${p.start_time}`}
      ListHeaderComponent={header}
      renderItem={({ item }) => (
        <View style={styles.process}>
          <View style={{ flex: 1 }}>
            <Label numberOfLines={1}>{item.name}</Label>
            <Label kind="muted">
              {Math.round(item.cpu_percent)}% · {size(item.memory)}
            </Label>
          </View>
          {allowed.control && (
            <Button
              title="End"
              kind="quiet"
              onPress={() =>
                confirm(
                  `End “${item.name}”?`,
                  "End",
                  () => void run({ do: "kill", pid: item.pid, start_time: item.start_time }),
                )
              }
            />
          )}
        </View>
      )}
      ListFooterComponent={
        <Button
          title="Remove this computer"
          kind="quiet"
          onPress={() =>
            confirm(`Remove “${host.name}” from this phone?`, "Remove", () => {
              void client.forget(host).then(() => onBack());
            })
          }
        />
      }
    />
  );
}

function Meter({ name, part, detail }: { name: string; part: number; detail?: string }) {
  const percent = Math.round(Math.min(1, Math.max(0, part || 0)) * 100);
  return (
    <View accessible accessibilityLabel={`${name} ${detail ?? `${percent}%`}`} style={{ gap: 6 }}>
      <View style={styles.row}>
        <Label style={{ flex: 1 }}>{name}</Label>
        <Label kind="muted">{detail ?? `${percent}%`}</Label>
      </View>
      <View style={styles.track}>
        <View
          style={{
            width: `${percent}%`,
            height: "100%",
            backgroundColor: percent > 90 ? color.danger : color.accent,
          }}
        />
      </View>
    </View>
  );
}

const styles = StyleSheet.create({
  list: { width: "100%", maxWidth: 640, alignSelf: "center", paddingHorizontal: 20 },
  header: { gap: 18, paddingVertical: 20 },
  row: { flexDirection: "row", alignItems: "center", gap: 10 },
  wrap: { flexDirection: "row", flexWrap: "wrap", gap: 10 },
  track: { height: 8, borderRadius: 4, overflow: "hidden", backgroundColor: color.line },
  input: {
    color: color.text,
    backgroundColor: color.raised,
    borderRadius: 8,
    padding: 12,
    fontSize: 16,
  },
  process: {
    flexDirection: "row",
    alignItems: "center",
    paddingVertical: 8,
    borderTopWidth: StyleSheet.hairlineWidth,
    borderColor: color.line,
  },
});
