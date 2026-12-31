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
  shell,
  systemPreferences,
  type IpcMainInvokeEvent,
} from "electron";
import { createIndicator, updateIndicator } from "./indicator.ts";
import { Share, type Setup } from "./share.ts";

// Otherwise direct connections on the same network can fail: hosts cannot
// look up the made-up names Chromium uses instead of addresses.
app.commandLine.appendSwitch("disable-features", "WebRtcHideLocalIpsWithMdns");

let window: BrowserWindow | undefined;
let quitting = false;
let clipboardTimer: NodeJS.Timeout | undefined;
let lastClipboard = "";

const file = () => join(app.getPath("userData"), "identity");

const share = new Share({
  home: join(app.getPath("userData"), "host"),
  changed() {
    updateIndicator();
    window?.webContents.send("share", share.state);
  },
  pairRequested: showWindow,
});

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

  shareState: () => share.state,
  shareSetUp: (value: unknown) => share.setUp(value as Setup),
  shareEnable: (on: unknown) => share.enable(on === true),
  shareAsk: (request: unknown) => share.ask(request),

  openAtLogin(on: unknown): boolean {
    if (typeof on === "boolean") app.setLoginItemSettings({ openAtLogin: on });
    return app.getLoginItemSettings().openAtLogin;
  },

  /** What macOS still blocks. Other systems do not ask. */
  blocked(): string[] {
    if (process.platform !== "darwin") return [];
    const list = [];
    if (systemPreferences.getMediaAccessStatus("screen") !== "granted") list.push("screen");
    if (!systemPreferences.isTrustedAccessibilityClient(false)) list.push("control");
    return list;
  },

  async openPrivacySettings(which: unknown): Promise<void> {
    const page = which === "screen" ? "Privacy_ScreenCapture" : "Privacy_Accessibility";
    if (which === "control") systemPreferences.isTrustedAccessibilityClient(true);
    await shell.openExternal(`x-apple.systempreferences:com.apple.preference.security?${page}`);
  },

  fullScreen(): void {
    window?.setFullScreen(!window.isFullScreen());
  },
};

function showWindow(): void {
  if (!window) createWindow();
  window?.show();
  window?.focus();
}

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
  // While sharing, closing the window keeps the app in the menu bar or tray.
  window.on("close", (event) => {
    if (quitting || !share.state.enabled) return;
    event.preventDefault();
    window?.hide();
  });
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
  app.on("second-instance", showWindow);
  app.on("before-quit", () => {
    quitting = true;
    share.stop();
  });
  app.on("window-all-closed", () => {
    if (process.platform !== "darwin") app.quit();
  });
  app.on("activate", showWindow);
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
    createIndicator({ share, open: showWindow });
    // Some Linux desktops have no keyring. The file is still readable only by this user.
    if (process.platform === "linux" && !safeStorage.isEncryptionAvailable()) {
      safeStorage.setUsePlainTextEncryption(true);
    }
    createWindow();
    void share.start();
  });
}
