import type { Client, Session } from "@srd/client";
import { useEffect, useReducer, useState } from "react";
import { Home } from "./Home.tsx";
import { Viewer } from "./Viewer.tsx";

export function App({ client }: { client: Client }) {
  const [session, setSession] = useState<Session>();
  const [message, setMessage] = useState("");
  const [, refresh] = useReducer((n: number) => n + 1, 0);
  useEffect(() => client.on("change", refresh), [client]);

  if (session) {
    return (
      <Viewer
        session={session}
        onEnd={(text) => {
          session.close();
          setSession(undefined);
          setMessage(text);
        }}
      />
    );
  }
  return (
    <Home
      client={client}
      message={message}
      onOpen={(host, video) => {
        setMessage("");
        setSession(client.openSession(host, { video }));
      }}
    />
  );
}
