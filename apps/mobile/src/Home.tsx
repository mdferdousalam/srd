import type { Client, Host } from "@srd/client";
import { Pressable, ScrollView, StyleSheet, View } from "react-native";
import { Button, color, Label } from "./ui.tsx";

interface Props {
  client: Client;
  message?: string;
  onAdd: () => void;
  onOpen: (host: Host) => void;
}

export function Home({ client, message, onAdd, onOpen }: Props) {
  return (
    <ScrollView contentContainerStyle={styles.page}>
      <Label kind="title" accessibilityRole="header">
        Your computers
      </Label>
      {message ? <Label kind="error">{message}</Label> : null}
      {client.hosts.length === 0 && (
        <Label kind="muted">
          None yet. On your computer, open SRD and choose “Pair a device”. Then add it here.
        </Label>
      )}
      {client.hosts.map((host) => {
        const online = client.isOnline(host);
        const status = !client.isServerConnected(host)
          ? "Cannot reach the server"
          : online
            ? "Online"
            : "Offline";
        return (
          <Pressable
            key={host.id}
            accessibilityRole="button"
            accessibilityLabel={`${host.name}, ${status}`}
            onPress={() => onOpen(host)}
            style={({ pressed }) => [styles.host, pressed && { opacity: 0.6 }]}
          >
            <View style={[styles.dot, online && { backgroundColor: "#4cc38a" }]} />
            <View style={{ flex: 1 }}>
              <Label numberOfLines={1}>{host.name}</Label>
              <Label kind="muted">{status}</Label>
            </View>
          </Pressable>
        );
      })}
      <Button title="Add computer" kind="primary" onPress={onAdd} />
    </ScrollView>
  );
}

const styles = StyleSheet.create({
  page: { padding: 20, gap: 16, width: "100%", maxWidth: 640, alignSelf: "center" },
  host: {
    flexDirection: "row",
    alignItems: "center",
    gap: 14,
    padding: 16,
    borderRadius: 10,
    backgroundColor: color.raised,
  },
  dot: { width: 10, height: 10, borderRadius: 5, backgroundColor: color.line },
});
