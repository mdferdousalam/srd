import { Client, type Host } from "@srd/client";
import { deviceName, modelName } from "expo-device";
import * as SecureStore from "expo-secure-store";
import { StatusBar } from "expo-status-bar";
import { useEffect, useReducer, useState } from "react";
import { BackHandler, Linking, View } from "react-native";
import { SafeAreaProvider, SafeAreaView } from "react-native-safe-area-context";
import { Add } from "./Add.tsx";
import { Computer } from "./Computer.tsx";
import { Home } from "./Home.tsx";
import { Lock } from "./Lock.tsx";
import { Remote } from "./Remote.tsx";
import { color, Label } from "./ui.tsx";

const options = { keychainAccessible: SecureStore.WHEN_UNLOCKED_THIS_DEVICE_ONLY };
const storage = {
  load: () => SecureStore.getItemAsync("identity", options),
  save: (value: string) => SecureStore.setItemAsync("identity", value, options),
};

type Screen =
  | { name: "home"; message?: string }
  | { name: "add"; link?: string }
  | { name: "computer" | "remote"; host: Host };

export function App() {
  const [client, setClient] = useState<Client>();
  const [error, setError] = useState("");
  const [screen, setScreen] = useState<Screen>({ name: "home" });
  const [, refresh] = useReducer((n: number) => n + 1, 0);
  const home = (message?: string) => setScreen({ name: "home", message });

  useEffect(() => {
    let opened: Client | undefined;
    Client.open(storage, deviceName ?? modelName ?? "Phone").then(
      (c) => {
        opened = c;
        c.on("change", refresh);
        setClient(c);
      },
      (e) => setError(String(e)),
    );
    return () => opened?.close();
  }, []);

  useEffect(() => {
    // A link only fills in the form. Pairing still needs a tap.
    const open = (url: string | null | undefined) => {
      if (url?.startsWith("srd://pair")) setScreen({ name: "add", link: url });
    };
    void Linking.getInitialURL().then(open);
    const links = Linking.addEventListener("url", ({ url }) => open(url));
    return () => links.remove();
  }, []);

  const atHome = screen.name === "home";
  useEffect(() => {
    if (atHome) return;
    const back = BackHandler.addEventListener("hardwareBackPress", () => {
      home();
      return true;
    });
    return () => back.remove();
  }, [atHome]);

  function content() {
    if (error) return <Label kind="error">Your saved keys could not be read. {error}</Label>;
    if (!client) return null;
    switch (screen.name) {
      case "home":
        return (
          <Home
            client={client}
            message={screen.message}
            onAdd={() => setScreen({ name: "add" })}
            onOpen={(host) => setScreen({ name: "computer", host })}
          />
        );
      case "add":
        return <Add key={screen.link} client={client} link={screen.link} onDone={() => home()} />;
      case "computer":
        return (
          <Computer
            client={client}
            host={screen.host}
            onConnect={() => setScreen({ name: "remote", host: screen.host })}
            onBack={home}
          />
        );
      case "remote":
        return <Remote client={client} host={screen.host} onEnd={home} />;
    }
  }

  return (
    <SafeAreaProvider>
      <StatusBar style="light" hidden={screen.name === "remote"} />
      <View style={{ flex: 1, backgroundColor: screen.name === "remote" ? "#000" : color.back }}>
        <SafeAreaView style={{ flex: 1 }}>
          <Lock>{content()}</Lock>
        </SafeAreaView>
      </View>
    </SafeAreaProvider>
  );
}
