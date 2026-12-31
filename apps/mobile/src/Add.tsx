import { parseLink, type Client } from "@srd/client";
import { CameraView, useCameraPermissions } from "expo-camera";
import { useRef, useState } from "react";
import { ScrollView, StyleSheet, TextInput, View } from "react-native";
import { Button, color, Label } from "./ui.tsx";

interface Props {
  client: Client;
  link?: string;
  onDone: () => void;
}

export function Add({ client, link: initial = "", onDone }: Props) {
  const [permission, askPermission] = useCameraPermissions();
  const [link, setLink] = useState(initial);
  const [scanning, setScanning] = useState(false);
  const [waiting, setWaiting] = useState(false);
  const [error, setError] = useState("");
  const scanned = useRef(false);

  async function pair(text: string) {
    setError("");
    setWaiting(true);
    try {
      await client.pair(text);
      onDone();
    } catch (e) {
      setError((e as Error).message);
      setWaiting(false);
    }
  }

  async function scan() {
    setError("");
    const allowed = permission?.granted || (await askPermission()).granted;
    if (!allowed) setError("SRD may not use the camera. Allow it in Settings, or paste the link.");
    scanned.current = false;
    setScanning(allowed);
  }

  let server = "";
  try {
    server = parseLink(link).server;
  } catch {
    // Shown only after the person tries to pair.
  }

  if (waiting) {
    return (
      <View style={[styles.page, { flex: 1, justifyContent: "center" }]}>
        <Label kind="title">Confirm on your computer</Label>
        <Label kind="muted">It must show this same code:</Label>
        <Label kind="title">{client.codeFor(link)}</Label>
        <Button title="Cancel" onPress={onDone} />
      </View>
    );
  }
  if (scanning) {
    return (
      <View style={{ flex: 1 }}>
        <CameraView
          style={{ flex: 1 }}
          barcodeScannerSettings={{ barcodeTypes: ["qr"] }}
          onBarcodeScanned={({ data }) => {
            // The camera reports the same code many times.
            if (scanned.current || !data.startsWith("srd://")) return;
            scanned.current = true;
            setScanning(false);
            setLink(data);
            void pair(data);
          }}
        />
        <View style={styles.page}>
          <Label>Point the camera at the code on your computer.</Label>
          <Button title="Cancel" onPress={() => setScanning(false)} />
        </View>
      </View>
    );
  }
  return (
    <ScrollView contentContainerStyle={styles.page} keyboardShouldPersistTaps="handled">
      <Label kind="title" accessibilityRole="header">
        Add computer
      </Label>
      <Label kind="muted">On your computer, open SRD and choose “Pair a device”.</Label>
      <Button title="Scan code" kind="primary" onPress={() => void scan()} />
      <Label kind="muted">Or paste its link:</Label>
      <TextInput
        accessibilityLabel="Pairing link"
        style={styles.input}
        value={link}
        onChangeText={setLink}
        placeholder="srd://pair?…"
        placeholderTextColor={color.muted}
        autoCapitalize="none"
        autoCorrect={false}
        spellCheck={false}
      />
      {server ? <Label kind="muted">Server: {server}</Label> : null}
      {error ? <Label kind="error">{error}</Label> : null}
      <Button title="Pair" disabled={!link.trim()} onPress={() => void pair(link)} />
      <Button title="Back" kind="quiet" onPress={onDone} />
    </ScrollView>
  );
}

const styles = StyleSheet.create({
  page: { padding: 20, gap: 16, width: "100%", maxWidth: 640, alignSelf: "center" },
  input: {
    color: color.text,
    backgroundColor: color.raised,
    borderColor: color.line,
    borderWidth: 1,
    borderRadius: 8,
    padding: 12,
    fontSize: 15,
  },
});
