import { contextBridge, ipcRenderer } from "electron";
import type { Answer, Request, Setup, ShareState } from "../main/share.ts";

const api = {
  platform: process.platform,
  name: (): Promise<string> => ipcRenderer.invoke("name"),
  load: (): Promise<string | null> => ipcRenderer.invoke("load"),
  save: (value: string): Promise<void> => ipcRenderer.invoke("save", value),
  captureKeys: (on: boolean): Promise<void> => ipcRenderer.invoke("captureKeys", on),
  watchClipboard: (on: boolean): Promise<void> => ipcRenderer.invoke("watchClipboard", on),
  writeClipboard: (text: string): Promise<void> => ipcRenderer.invoke("writeClipboard", text),
  shareState: (): Promise<ShareState> => ipcRenderer.invoke("shareState"),
  shareSetUp: (setup: Setup): Promise<void> => ipcRenderer.invoke("shareSetUp", setup),
  shareEnable: (on: boolean): Promise<void> => ipcRenderer.invoke("shareEnable", on),
  shareAsk: (request: Request): Promise<Answer> => ipcRenderer.invoke("shareAsk", request),
  openAtLogin: (on?: boolean): Promise<boolean> => ipcRenderer.invoke("openAtLogin", on),
  blocked: (): Promise<string[]> => ipcRenderer.invoke("blocked"),
  openPrivacySettings: (which: string): Promise<void> =>
    ipcRenderer.invoke("openPrivacySettings", which),
  onShare(listener: (state: ShareState) => void): () => void {
    const handler = (_: unknown, state: ShareState) => listener(state);
    ipcRenderer.on("share", handler);
    return () => ipcRenderer.off("share", handler);
  },
  fullScreen: (): Promise<void> => ipcRenderer.invoke("fullScreen"),
  onClipboard(listener: (text: string) => void): () => void {
    const handler = (_: unknown, text: string) => listener(text);
    ipcRenderer.on("clipboard", handler);
    return () => ipcRenderer.off("clipboard", handler);
  },
};

export type Api = typeof api;
contextBridge.exposeInMainWorld("srd", api);
