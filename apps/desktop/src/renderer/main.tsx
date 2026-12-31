import { Client } from "@srd/client";
import { createRoot } from "react-dom/client";
import type { Api } from "../preload/index.ts";
import { App } from "./App.tsx";
import "./style.css";

declare global {
  interface Window {
    srd: Api;
  }
}

const root = createRoot(document.getElementById("root")!);
try {
  const client = await Client.open(window.srd, await window.srd.name());
  root.render(<App client={client} />);
} catch (error) {
  root.render(
    <main className="home">
      <h1>SRD cannot start</h1>
      <p className="error">Your saved keys could not be read. {String(error)}</p>
    </main>,
  );
}
