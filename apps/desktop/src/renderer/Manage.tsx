import type { HostInfo, PowerOp, Process, Reply, Session, Stats } from "@srd/client";
import { useEffect, useState } from "react";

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

function uptime(seconds: number): string {
  const hours = Math.floor(seconds / 3600);
  if (hours >= 24) return `${Math.floor(hours / 24)} d ${hours % 24} h`;
  return `${hours} h ${Math.floor((seconds % 3600) / 60)} min`;
}

interface Props {
  session: Session;
  info: HostInfo | undefined;
  connected: boolean;
}

export function Manage({ session, info, connected }: Props) {
  const [stats, setStats] = useState<Stats>();
  const [processes, setProcesses] = useState<Process[]>([]);
  const [filter, setFilter] = useState("");
  /** The action waiting for a second click. */
  const [asking, setAsking] = useState("");
  const [message, setMessage] = useState("");

  useEffect(() => {
    if (!connected) return;
    let stopped = false;
    async function load() {
      while (!stopped) {
        const [s, p] = await Promise.all([
          session.request({ do: "stats" }),
          session.request({ do: "processes" }),
        ]);
        if (stopped) return;
        if (s.kind === "stats") setStats(s);
        else setMessage(problem(s));
        if (p.kind === "processes") setProcesses(p.list);
        await new Promise((r) => setTimeout(r, 2000));
      }
    }
    void load();
    return () => void (stopped = true);
  }, [session, connected]);

  async function run(action: Parameters<Session["request"]>[0]) {
    setAsking("");
    setMessage(problem(await session.request(action)) || "Done.");
  }

  const allowed = info?.permissions;
  const shown = processes
    .filter((p) => p.name.toLowerCase().includes(filter.toLowerCase()))
    .slice(0, 100);
  return (
    <aside className="manage">
      {stats && (
        <section className="stats">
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
          <small>On for {uptime(stats.uptime_secs)}</small>
        </section>
      )}
      {allowed?.power && (
        <section className="row wrap">
          {POWER.map(([op, label]) =>
            asking === op ? (
              <button key={op} className="danger" onClick={() => void run({ do: "power", op })}>
                {label} now?
              </button>
            ) : (
              <button
                key={op}
                onClick={() => (op === "lock" ? void run({ do: "power", op }) : setAsking(op))}
              >
                {label}
              </button>
            ),
          )}
        </section>
      )}
      <p role="status">{message}</p>
      <input
        type="search"
        aria-label="Find a process"
        placeholder="Find a process"
        value={filter}
        onChange={(event) => setFilter(event.target.value)}
      />
      <table>
        <thead>
          <tr>
            <th>Process</th>
            <th>CPU</th>
            <th>Memory</th>
            <th />
          </tr>
        </thead>
        <tbody>
          {shown.map((p) => {
            const key = `${p.pid}-${p.start_time}`;
            return (
              <tr key={key}>
                <td title={`${p.name} (${p.pid})`}>{p.name}</td>
                <td>{Math.round(p.cpu_percent)}%</td>
                <td>{size(p.memory)}</td>
                <td>
                  {allowed?.control &&
                    (asking === key ? (
                      <button
                        className="danger"
                        onClick={() =>
                          void run({ do: "kill", pid: p.pid, start_time: p.start_time })
                        }
                      >
                        End now?
                      </button>
                    ) : (
                      <button className="quiet" onClick={() => setAsking(key)}>
                        End
                      </button>
                    ))}
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </aside>
  );
}

function Meter({ name, part, detail }: { name: string; part: number; detail?: string }) {
  return (
    <label>
      <span>{name}</span>
      <span>{detail ?? `${Math.round(part * 100)}%`}</span>
      <meter value={part || 0} high={0.9} />
    </label>
  );
}
