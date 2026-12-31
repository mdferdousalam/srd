import type { Client, Host } from "@srd/client";
import { useState } from "react";
import { ThisComputer } from "./ThisComputer.tsx";

interface Props {
  client: Client;
  message: string;
  onOpen: (host: Host, video: boolean) => void;
}

export function Home({ client, message, onOpen }: Props) {
  const [adding, setAdding] = useState(false);
  return (
    <main className="home">
      <header>
        <h1>Your computers</h1>
        {!adding && <button onClick={() => setAdding(true)}>Add computer</button>}
      </header>
      {message && (
        <p className="error" role="alert">
          {message}
        </p>
      )}
      {adding && (
        <Add client={client} onDone={() => setAdding(false)} canCancel={client.hosts.length > 0} />
      )}
      {client.hosts.length === 0 && !adding && (
        <p className="muted">
          None yet. Add a computer to control it from here, or share this one below.
        </p>
      )}
      <ul className="hosts">
        {client.hosts.map((host) => (
          <Computer key={host.id} {...{ client, host, onOpen }} />
        ))}
      </ul>
      <ThisComputer />
    </main>
  );
}

function Computer({
  client,
  host,
  onOpen,
}: { client: Client; host: Host } & Pick<Props, "onOpen">) {
  const [removing, setRemoving] = useState(false);
  const online = client.isOnline(host);
  const status = !client.isServerConnected(host)
    ? "Cannot reach the server"
    : online
      ? "Online"
      : "Offline";
  return (
    <li>
      <span className={online ? "dot on" : "dot"} />
      <div className="grow">
        <strong>{host.name}</strong>
        <small>
          {status} · {host.server}
        </small>
      </div>
      {removing ? (
        <>
          <span>Remove from this list?</span>
          <button className="danger" onClick={() => void client.forget(host)}>
            Remove
          </button>
          <button onClick={() => setRemoving(false)}>Keep</button>
        </>
      ) : (
        <>
          <button className="quiet" onClick={() => setRemoving(true)}>
            Remove
          </button>
          <button disabled={!online} onClick={() => onOpen(host, false)}>
            Manage
          </button>
          <button className="primary" disabled={!online} onClick={() => onOpen(host, true)}>
            Connect
          </button>
        </>
      )}
    </li>
  );
}

function Add(props: { client: Client; onDone: () => void; canCancel: boolean }) {
  const [link, setLink] = useState("");
  const [waiting, setWaiting] = useState(false);
  const [error, setError] = useState("");

  async function submit() {
    setError("");
    setWaiting(true);
    try {
      await props.client.pair(link);
      props.onDone();
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setWaiting(false);
    }
  }

  return (
    <form
      className="add"
      onSubmit={(event) => {
        event.preventDefault();
        void submit();
      }}
    >
      <p>
        On the computer you want to reach, open SRD and choose <b>Pair a device</b>. Then paste its
        link here.
      </p>
      <div className="row">
        <input
          aria-label="Pairing link"
          placeholder="srd://pair?…"
          value={link}
          onChange={(event) => setLink(event.target.value)}
          disabled={waiting}
          spellCheck={false}
          autoFocus
        />
        <button className="primary" disabled={waiting || !link.trim()}>
          {waiting ? "Waiting…" : "Pair"}
        </button>
        {props.canCancel && !waiting && (
          <button type="button" onClick={props.onDone}>
            Cancel
          </button>
        )}
      </div>
      {waiting && <p>
          Confirm on the other computer. It must show <b>{props.client.codeFor(link)}</b>.
        </p>}
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
    </form>
  );
}
