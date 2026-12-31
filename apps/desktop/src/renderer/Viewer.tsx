import type { Button, HostInfo, Session, Status } from "@srd/client";
import { useEffect, useRef, useState, type PointerEvent } from "react";
import { Keyboard } from "./keyboard.ts";
import { Manage } from "./Manage.tsx";

const BUTTONS: (Button | undefined)[] = ["left", "middle", "right"];
const STATUS: Record<Status, string> = {
  connecting: "Connecting…",
  connected: "Connected",
  reconnecting: "Connection lost. Trying again…",
  ended: "Ended",
};
const { srd } = window;
const onMac = srd.platform === "darwin";

interface Props {
  session: Session;
  onEnd: (message: string) => void;
}

export function Viewer({ session, onEnd }: Props) {
  const [status, setStatus] = useState(session.status);
  const [info, setInfo] = useState<HostInfo | undefined>(session.info);
  const [managing, setManaging] = useState(!session.video);
  const [blocked, setBlocked] = useState("");
  const [swap, setSwap] = useState(true);
  const [latency, setLatency] = useState<number>();
  const video = useRef<HTMLVideoElement>(null);

  useEffect(() => {
    const show = (stream: MediaStream) => {
      if (video.current) video.current.srcObject = stream;
    };
    const stops = [
      session.on("status", (next) => {
        setStatus(next);
        if (next === "ended") onEnd(session.message);
      }),
      session.on("info", setInfo),
      session.on("stream", show),
      session.on("inputBlocked", setBlocked),
    ];
    if (session.stream) show(session.stream);
    if (session.status === "ended") onEnd(session.message);
    const timer = setInterval(() => setLatency(session.latency), 1000);
    return () => {
      clearInterval(timer);
      stops.forEach((stop) => stop());
    };
    // `onEnd` only sets state, so an old copy works too.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [session]);

  const canClip = session.video && status === "connected" && info?.permissions.clipboard === true;
  useEffect(() => {
    if (!canClip) return;
    void srd.watchClipboard(true);
    const stops = [
      srd.onClipboard((text) => session.sendClipboard(text)),
      session.on("clipboard", (text) => void srd.writeClipboard(text)),
    ];
    return () => {
      stops.forEach((stop) => stop());
      void srd.watchClipboard(false);
    };
  }, [session, canClip]);

  const canControl = info?.permissions.control === true;
  const mixed = info !== undefined && (info.os === "macos") !== onMac;
  return (
    <div className="viewer">
      <nav>
        <strong>{info?.name ?? "…"}</strong>
        <span className="grow muted" data-testid="status">
          {STATUS[status]}
          {status === "connected" && latency !== undefined && ` · ${Math.round(latency)} ms`}
          {info && session.video && !canControl && " · View only"}
        </span>
        {session.video && info && info.displays.length > 1 && (
          <select
            aria-label="Display"
            value={info.display ?? undefined}
            onChange={(event) => session.selectDisplay(Number(event.target.value))}
          >
            {info.displays.map((d, i) => (
              <option key={d.id} value={d.id}>
                {d.name || `Display ${i + 1}`}
              </option>
            ))}
          </select>
        )}
        {session.video && mixed && canControl && (
          <label title="Makes shortcuts such as copy and paste use the same keys on both computers">
            <input
              type="checkbox"
              checked={swap}
              onChange={(event) => setSwap(event.target.checked)}
            />
            Swap Cmd and Ctrl
          </label>
        )}
        {session.video && (
          <>
            <button aria-pressed={managing} onClick={() => setManaging(!managing)}>
              Manage
            </button>
            <button onClick={() => void srd.fullScreen()}>Full screen</button>
          </>
        )}
        <button className="danger" onClick={() => onEnd("")}>
          Disconnect
        </button>
      </nav>
      {blocked && (
        <p className="error" role="alert">
          That computer is blocking mouse and keyboard control. Allow SRD in its accessibility
          settings. ({blocked})
        </p>
      )}
      <div className="stage">
        {session.video && (
          <Screen
            session={session}
            video={video}
            control={canControl && status === "connected"}
            swap={swap && mixed}
            // The Mac's picture already contains its pointer.
            hidePointer={info?.os === "macos"}
          />
        )}
        {managing && <Manage session={session} info={info} connected={status === "connected"} />}
      </div>
    </div>
  );
}

function Screen(props: {
  session: Session;
  video: React.RefObject<HTMLVideoElement | null>;
  control: boolean;
  swap: boolean;
  hidePointer: boolean;
}) {
  const { session, video, control, swap } = props;
  const surface = useRef<HTMLDivElement>(null);
  const keyboard = useRef<Keyboard>(undefined);

  useEffect(() => {
    const element = surface.current!;
    if (!control) return;
    const keys = new Keyboard((event) => session.input(event), onMac, swap);
    keyboard.current = keys;
    const onKey = (event: KeyboardEvent) => {
      event.preventDefault();
      event.stopPropagation();
      if (event.isComposing) return;
      if (event.type === "keydown") keys.down(event);
      else keys.up(event);
    };
    const onFocus = () => void srd.captureKeys(true);
    const onBlur = () => {
      keys.releaseAll();
      void srd.captureKeys(false);
    };
    // React's wheel listener cannot stop the page from scrolling.
    const onWheel = (event: WheelEvent) => {
      event.preventDefault();
      const unit = event.deltaMode === WheelEvent.DOM_DELTA_PIXEL ? 40 : 1;
      session.input({ type: "scroll", dx: event.deltaX / unit, dy: event.deltaY / unit });
    };
    element.addEventListener("keydown", onKey);
    element.addEventListener("keyup", onKey);
    element.addEventListener("focus", onFocus);
    element.addEventListener("blur", onBlur);
    element.addEventListener("wheel", onWheel, { passive: false });
    if (document.activeElement === element) onFocus();
    else element.focus();
    return () => {
      onBlur();
      element.removeEventListener("keydown", onKey);
      element.removeEventListener("keyup", onKey);
      element.removeEventListener("focus", onFocus);
      element.removeEventListener("blur", onBlur);
      element.removeEventListener("wheel", onWheel);
    };
  }, [session, control, swap]);

  /** Position on the remote screen, without the black bars around the picture. */
  function locate(event: PointerEvent): [number, number] {
    const { videoWidth, videoHeight } = video.current!;
    const box = video.current!.getBoundingClientRect();
    const scale = Math.min(box.width / (videoWidth || 1), box.height / (videoHeight || 1));
    const [width, height] = [videoWidth * scale || 1, videoHeight * scale || 1];
    return [
      (event.clientX - box.left - (box.width - width) / 2) / width,
      (event.clientY - box.top - (box.height - height) / 2) / height,
    ];
  }

  function onButton(event: PointerEvent, down: boolean) {
    const button = BUTTONS[event.button];
    if (!control || !button) return;
    if (down) {
      surface.current!.focus();
      // Keeps a drag working when the pointer leaves the window.
      surface.current!.setPointerCapture(event.pointerId);
    }
    const [x, y] = locate(event);
    session.button(button, down, x, y);
  }

  return (
    <div
      ref={surface}
      className={props.control && props.hidePointer ? "screen own-pointer" : "screen"}
      tabIndex={0}
      data-testid="screen"
      onPointerMove={(event) => {
        if (!control) return;
        session.pointer(...locate(event));
        // While one button is held, others arrive as moves.
        if (event.button > 0) onButton(event, (event.buttons & (event.button === 1 ? 4 : 2)) !== 0);
      }}
      onPointerDown={(event) => onButton(event, true)}
      onPointerUp={(event) => onButton(event, false)}
      onContextMenu={(event) => event.preventDefault()}
    >
      <video ref={video} autoPlay muted playsInline disablePictureInPicture />
    </div>
  );
}
