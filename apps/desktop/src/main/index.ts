import { readFile, rename, writeFile } from "node:fs/promises";
import { hostname } from "node:os";
import { join } from "node:path";
import {
  app,
  BrowserWindow,
  clipboard,
  ipcMain,
  Menu,
  safeStorage,
  session,
  type IpcMainInvokeEvent,
} from "electron";

// Otherwise direct connections on the same network can fail: hosts cannot
// look up the made-up names Chromium uses instead of addresses.
app.commandLine.appendSwitch("disable-features", "WebRtcHideLocalIpsWithMdns");

let window: BrowserWindow | undefined;
let clipboardTimer: NodeJS.Timeout | undefined;
let lastClipboard = "";

const file = () => join(app.getPath("userData"), "identity");

/** The page can only call these. Each call is checked to come from our own window. */
const calls = {
  name: () => hostname().replace(/\.local$/, ""),

  async load(): Promise<string | null> {
    let data: Buffer;
    try {
      data = await readFile(file());
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code === "ENOENT") return null;
      throw error;
    }
    return safeStorage.decryptString(data);
  },

  async save(value: unknown): Promise<void> {
    if (typeof value !== "string") throw new Error("invalid value");
    // Replacing in one step means a crash cannot lose the pairings.
    await writeFile(`${file()}.new`, safeStorage.encryptString(value), { mode: 0o600 });
    await rename(`${file()}.new`, file());
  },

  /** While on, keys such as Cmd+W go to the remote computer, not to this app. */
  captureKeys(on: unknown): void {
    window?.webContents.setIgnoreMenuShortcuts(on === true);
  },

  /** Reports local clipboard changes while a session uses the clipboard. */
  async watchClipboard(on: unknown): Promise<void> {
    clearInterval(clipboardTimer);
    if (on !== true) return;
    // What was copied before the session is not sent.
    lastClipboard = await clipboard.readText();
    clearInterval(clipboardTimer);
    clipboardTimer = setInterval(async () => {
      const text = await clipboard.readText();
      if (text === lastClipboard) return;
      lastClipboard = text;
      window?.webContents.send("clipboard", text);
    }, 500);
  },

  async writeClipboard(text: unknown): Promise<void> {
    if (typeof text !== "string") return;
    lastClipboard = text;
    await clipboard.writeText(text);
  },

  fullScreen(): void {
    window?.setFullScreen(!window.isFullScreen());
  },
};

function createWindow(): void {
  window = new BrowserWindow({
    width: 1120,
    height: 740,
    minWidth: 480,
    minHeight: 400,
    title: "SRD",
    backgroundColor: "#111418",
    webPreferences: {
      preload: join(import.meta.dirname, "../preload/index.cjs"),
      sandbox: true,
      contextIsolation: true,
      nodeIntegration: false,
      // A session must stay smooth when another window is in front.
      backgroundThrottling: false,
    },
  });
  const { webContents } = window;
  webContents.setWindowOpenHandler(() => ({ action: "deny" }));
  webContents.on("will-navigate", (event) => event.preventDefault());
  webContents.on("render-process-gone", () => void calls.watchClipboard(false));
  window.on("closed", () => {
    void calls.watchClipboard(false);
    window = undefined;
  });
  const dev = process.env.ELECTRON_RENDERER_URL;
  if (dev && !app.isPackaged) void window.loadURL(dev);
  else void window.loadFile(join(import.meta.dirname, "../renderer/index.html"));
}

if (!app.requestSingleInstanceLock()) {
  app.quit();
} else {
  app.on("second-instance", () => {
    window?.restore();
    window?.focus();
  });
  app.on("window-all-closed", () => {
    if (process.platform !== "darwin") app.quit();
  });
  app.on("activate", () => {
    if (!window) createWindow();
  });
  void app.whenReady().then(() => {
    // The page needs no camera, microphone or location.
    session.defaultSession.setPermissionRequestHandler((_, __, done) => done(false));
    session.defaultSession.setPermissionCheckHandler(() => false);
    for (const [name, call] of Object.entries(calls)) {
      ipcMain.handle(name, (event: IpcMainInvokeEvent, argument: unknown) => {
        if (!window || event.senderFrame !== window.webContents.mainFrame) return;
        return (call as (argument: unknown) => unknown)(argument);
      });
    }
    if (process.platform !== "darwin") Menu.setApplicationMenu(null);
    // Some Linux desktops have no keyring. The file is still readable only by this user.
    if (process.platform === "linux" && !safeStorage.isEncryptionAvailable()) {
      safeStorage.setUsePlainTextEncryption(true);
    }
    createWindow();
  });
}
