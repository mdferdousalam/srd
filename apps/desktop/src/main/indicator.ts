import { join } from "node:path";
import { BrowserWindow, ipcMain, Menu, nativeImage, screen, Tray } from "electron";
import type { Share } from "./share.ts";
import idle from "../../resources/tray.png?asset";
import idle2x from "../../resources/tray@2x.png?asset";
import active from "../../resources/tray-active.png?asset";
import active2x from "../../resources/tray-active@2x.png?asset";

interface Options {
  share: Share;
  open: () => void;
}

let options: Options;
let tray: Tray | undefined;
let banner: BrowserWindow | undefined;
let shown: string | null = null;

function icon(small: string, large: string) {
  const image = nativeImage.createFromPath(small);
  image.addRepresentation({ scaleFactor: 2, buffer: nativeImage.createFromPath(large).toPNG() });
  return image;
}

export function createIndicator(o: Options): void {
  options = o;
  ipcMain.handle("banner-disconnect", (event) => {
    if (event.sender === banner?.webContents) void o.share.ask({ do: "disconnect" });
  });
  updateIndicator();
}

/** The person at this computer can always see that it is shared, and by whom it is used. */
export function updateIndicator(): void {
  if (!options) return;
  const { share, open } = options;
  const viewer = share.state.status?.viewer ?? null;

  if (!share.state.enabled) {
    tray?.destroy();
    tray = undefined;
  } else {
    tray ??= new Tray(nativeImage.createEmpty());
    const image = viewer ? icon(active, active2x) : icon(idle, idle2x);
    // The menu bar recolours a template to fit. The active icon keeps its red dot.
    image.setTemplateImage(!viewer);
    tray.setImage(image);
    tray.setToolTip(viewer ? `SRD: ${viewer} is connected` : "SRD: this computer is shared");
    tray.setContextMenu(
      Menu.buildFromTemplate([
        { label: viewer ? `${viewer} is connected` : "Nobody is connected", enabled: false },
        {
          label: "Disconnect",
          enabled: viewer !== null,
          click: () => void share.ask({ do: "disconnect" }),
        },
        { type: "separator" },
        { label: "Open SRD", click: open },
        { label: "Stop sharing this computer", click: () => void share.enable(false) },
        { label: "Quit SRD", role: "quit" },
      ]),
    );
  }

  if (viewer === shown) return;
  shown = viewer;
  banner?.destroy();
  banner = viewer ? showBanner(viewer) : undefined;
}

function showBanner(viewer: string): BrowserWindow {
  const { workArea } = screen.getPrimaryDisplay();
  const width = 360;
  const window = new BrowserWindow({
    width,
    height: 44,
    x: Math.round(workArea.x + (workArea.width - width) / 2),
    y: workArea.y,
    frame: false,
    resizable: false,
    minimizable: false,
    maximizable: false,
    fullscreenable: false,
    // Must not take the keyboard from what the person is doing.
    focusable: false,
    alwaysOnTop: true,
    skipTaskbar: true,
    title: "SRD session",
    backgroundColor: "#8c2f26",
    show: false,
    webPreferences: {
      preload: join(import.meta.dirname, "../preload/banner.cjs"),
      sandbox: true,
      contextIsolation: true,
    },
  });
  window.setAlwaysOnTop(true, "screen-saver");
  window.setVisibleOnAllWorkspaces(true, {
    visibleOnFullScreen: true,
    skipTransformProcessType: true,
  });
  window.webContents.setWindowOpenHandler(() => ({ action: "deny" }));
  window.webContents.on("will-navigate", (event) => event.preventDefault());
  window.once("ready-to-show", () => window.showInactive());
  // The page shows the name as text, so it cannot contain markup.
  void window.loadFile(join(import.meta.dirname, "../renderer/banner.html"), {
    query: { viewer },
  });
  return window;
}
