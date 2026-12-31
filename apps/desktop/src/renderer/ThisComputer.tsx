import type { Permissions } from "@srd/client";
import { useEffect, useRef, useState } from "react";
import { encode } from "uqr";
import type { ShareState, Status } from "../main/share.ts";

const { srd } = window;
const LABELS: [keyof Permissions, string][] = [
  ["view", "See the screen"],
  ["control", "Use mouse and keyboard"],
  ["clipboard", "Share copied text"],
  ["power", "Lock, sleep, restart, shut down"],
];
const DEFAULT: Permissions = {
  view: true,
  control: true,
  clipboard: true,
  files: false,
  power: true,
  terminal: false,
};

/** Electron puts its own words before messages from the main process. */
const plain = (error: unknown) =>
  (error as Error).message.replace(/^Error invoking remote method '\w+': (Error: )?/, "");

export function ThisComputer() {
  const [state, setState] = useState<ShareState>();
  const [link, setLink] = useState("");
  const [message, setMessage] = useState("");
  useEffect(() => {
    void srd.shareState().then(setState);
    return srd.onShare(setState);
  }, []);

  useEffect(() => {
    if (!link) return;
    const timer = setTimeout(() => setLink(""), 120_000);
    return () => clearTimeout(timer);
  }, [link]);

  if (!state) return null;
  const { status } = state;

  async function pair() {
    setMessage("");
    const answer = await srd.shareAsk({ do: "pair" });
    if (answer.type === "link") setLink(answer.link);
    else if (answer.type === "error") setMessage(answer.message);
  }

  return (
    <section className="this">
      <h2>This computer</h2>
      {!state.setUp ? (
        <SetUp />
      ) : (
        <>
          <label className="check">
            <input
              type="checkbox"
              checked={state.enabled}
              onChange={(event) => void srd.shareEnable(event.target.checked)}
            />
            Let my paired devices use this computer
          </label>
          {state.enabled && (
            <>
              <p className="muted" data-testid="share-status">
                {status?.connected
                  ? `Available as “${status.name}” through ${status.server}`
                  : "Connecting to the server…"}
                {status?.viewer && ` · ${status.viewer} is connected`}
              </p>
              {state.error && !status?.connected && <p className="error">{state.error}</p>}
              <Blocked />
              <OpenAtLogin />
              <div className="row">
                <button disabled={!status?.connected} onClick={() => void pair()}>
                  Pair a device
                </button>
                {status?.viewer && (
                  <button
                    className="danger"
                    onClick={() => void srd.shareAsk({ do: "disconnect" })}
                  >
                    Disconnect {status.viewer}
                  </button>
                )}
              </div>
              {message && (
                <p role="status" className="muted">
                  {message}
                </p>
              )}
              {state.usedTwice && (
                <p className="error" role="alert">
                  Pairing was stopped: two devices used the same link. Somebody else may have seen it.
                </p>
              )}
              {link && !state.request && !state.usedTwice && <Link
                  link={link}
                  onClose={() => {
                    setLink("");
                    void srd.shareAsk({ do: "reject" });
                  }}
                />}
              {status && <Devices devices={status.devices} />}
            </>
          )}
        </>
      )}
      {state.request && (
        <Decide
          {...state.request}
          onDone={(text) => {
            setLink("");
            setMessage(text);
          }}
        />
      )}
    </section>
  );
}

function SetUp() {
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [name, setName] = useState("");
  useEffect(() => void srd.name().then(setName), []);
  if (!open) {
    return (
      <>
        <p className="muted">Not shared. Set it up to reach it from your other devices.</p>
        <button onClick={() => setOpen(true)}>Set up sharing</button>
      </>
    );
  }
  return (
    <form
      onSubmit={async (event) => {
        event.preventDefault();
        const form = new FormData(event.currentTarget);
        setBusy(true);
        setError("");
        try {
          await srd.shareSetUp({
            server: String(form.get("server")),
            token: String(form.get("token")),
            name,
          });
        } catch (e) {
          setError(plain(e));
          setBusy(false);
        }
      }}
    >
      <p className="muted">
        Run <code>srd-server enrol</code> on your server to get a code. It works once.
      </p>
      <label>
        Server
        <input name="server" placeholder="srd.example.com" required spellCheck={false} />
      </label>
      <label>
        Code
        <input name="token" required spellCheck={false} autoComplete="off" />
      </label>
      <label>
        Name of this computer
        <input
          value={name}
          onChange={(event) => setName(event.target.value)}
          required
          maxLength={64}
        />
      </label>
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
      <button className="primary" disabled={busy}>
        {busy ? "Setting up…" : "Share this computer"}
      </button>
    </form>
  );
}

/** macOS asks the user before an app may see the screen or press keys. */
function Blocked() {
  const [blocked, setBlocked] = useState<string[]>([]);
  useEffect(() => {
    const check = () => void srd.blocked().then(setBlocked);
    check();
    const timer = setInterval(check, 3000);
    return () => clearInterval(timer);
  }, []);
  return blocked.map((which) => (
    <div className="row" key={which}>
      <span className="error">
        {which === "screen"
          ? "macOS does not let SRD see the screen yet."
          : "macOS does not let SRD use the mouse and keyboard yet."}
      </span>
      <button onClick={() => void srd.openPrivacySettings(which)}>Open settings</button>
    </div>
  ));
}

function OpenAtLogin() {
  const [on, setOn] = useState(false);
  useEffect(() => void srd.openAtLogin().then(setOn), []);
  // Electron cannot do this on Linux.
  if (srd.platform === "linux") return null;
  return (
    <label className="check">
      <input
        type="checkbox"
        checked={on}
        onChange={async (event) => setOn(await srd.openAtLogin(event.target.checked))}
      />
      Open SRD when I log in
    </label>
  );
}

function Link({ link, onClose }: { link: string; onClose: () => void }) {
  const { data, size } = encode(link, { border: 3 });
  const path = data
    .flatMap((row, y) => row.map((dark, x) => (dark ? `M${x} ${y}h1v1h-1z` : "")))
    .join("");
  return (
    <div className="pair">
      <svg viewBox={`0 0 ${size} ${size}`} role="img" aria-label="Pairing code">
        <path d={path} fill="#000" shapeRendering="crispEdges" />
      </svg>
      <div className="grow">
        <p>Scan this with SRD on your phone, or paste the link into SRD on another computer.</p>
        <input
          readOnly
          aria-label="Link for the other device"
          value={link}
          onFocus={(event) => event.target.select()}
        />
        <p className="muted">It works once, for 2 minutes. Do not share it with anyone.</p>
        <button onClick={onClose}>Close</button>
      </div>
    </div>
  );
}

function Choices(props: { value: Permissions; onChange: (value: Permissions) => void }) {
  return (
    <div className="checks">
      {LABELS.map(([key, label]) => (
        <label className="check" key={key}>
          <input
            type="checkbox"
            checked={props.value[key]}
            onChange={(event) => props.onChange({ ...props.value, [key]: event.target.checked })}
          />
          {label}
        </label>
      ))}
    </div>
  );
}

function Decide(props: { name: string; code: string; onDone: (message: string) => void }) {
  const { name, code, onDone } = props;
  const [permissions, setPermissions] = useState(DEFAULT);
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => dialog.current?.showModal(), []);
  const reject = async () => {
    await srd.shareAsk({ do: "reject" });
    onDone("");
  };
  return (
    <dialog
      ref={dialog}
      onCancel={(event) => {
        event.preventDefault();
        void reject();
      }}
    >
      <h2>Let “{name}” use this computer?</h2>
      <p>Only continue if your device shows this same code:</p>
      <p className="code">{code}</p>
      <Choices value={permissions} onChange={setPermissions} />
      <p className="muted">Mouse and keyboard access is close to full access to this computer.</p>
      <div className="row">
        <button autoFocus onClick={() => void reject()}>
          Decline
        </button>
        <button
          className="primary"
          onClick={async () => {
            const answer = await srd.shareAsk({ do: "confirm", permissions });
            onDone(answer.type === "error" ? answer.message : `Paired with “${name}”.`);
          }}
        >
          Allow
        </button>
      </div>
    </dialog>
  );
}

/** Shows a change at once. The new `key` replaces it with what the host really saved. */
function DevicePermissions({ id, saved }: { id: string; saved: Permissions }) {
  const [value, setValue] = useState(saved);
  return (
    <Choices
      value={value}
      onChange={async (permissions) => {
        setValue(permissions);
        const answer = await srd.shareAsk({ do: "set_permissions", device: id, permissions });
        if (answer.type === "error") setValue(saved);
      }}
    />
  );
}

function Devices({ devices }: Pick<Status, "devices">) {
  const [removing, setRemoving] = useState("");
  return (
    <ul className="hosts">
      {devices.map(({ id, name, permissions }) => (
        <li key={id}>
          <div className="grow">
            <strong>{name}</strong>
            <DevicePermissions key={JSON.stringify(permissions)} id={id} saved={permissions} />
          </div>
          {removing === id ? (
            <button
              className="danger"
              onClick={() => void srd.shareAsk({ do: "revoke", device: id })}
            >
              Remove now?
            </button>
          ) : (
            <button className="quiet" onClick={() => setRemoving(id)}>
              Remove
            </button>
          )}
        </li>
      ))}
    </ul>
  );
}
