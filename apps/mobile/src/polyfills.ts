/** Gives the shared client the browser features it expects. Must load first. */
import { getRandomValues } from "expo-crypto";
import { registerGlobals } from "react-native-webrtc";

const target = globalThis as unknown as { crypto?: { getRandomValues?: unknown } };
target.crypto ??= {};
target.crypto.getRandomValues ??= getRandomValues;
registerGlobals();
