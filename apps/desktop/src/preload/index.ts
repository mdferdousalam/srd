import { contextBridge, ipcRenderer } from "electron";

const api = {
  platform: process.platform,
  name: (): Promise<string> => ipcRenderer.invoke("name"),
  load: (): Promise<string | null> => ipcRenderer.invoke("load"),
  save: (value: string): Promise<void> => ipcRenderer.invoke("save", value),
  captureKeys: (on: boolean): Promise<void> => ipcRenderer.invoke("captureKeys", on),
  watchClipboard: (on: boolean): Promise<void> => ipcRenderer.invoke("watchClipboard", on),
  writeClipboard: (text: string): Promise<void> => ipcRenderer.invoke("writeClipboard", text),
  fullScreen: (): Promise<void> => ipcRenderer.invoke("fullScreen"),
  onClipboard(listener: (text: string) => void): () => void {
    const handler = (_: unknown, text: string) => listener(text);
    ipcRenderer.on("clipboard", handler);
    return () => ipcRenderer.off("clipboard", handler);
  },
};

export type Api = typeof api;
contextBridge.exposeInMainWorld("srd", api);
