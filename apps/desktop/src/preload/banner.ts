import { contextBridge, ipcRenderer } from "electron";

contextBridge.exposeInMainWorld("disconnect", () => ipcRenderer.invoke("banner-disconnect"));
