/**
 * Android blocks unencrypted connections. This allows them only to the phone
 * itself, which development and tests reach through `adb reverse`.
 */
const { mkdirSync, writeFileSync } = require("node:fs");
const { join } = require("node:path");
const { AndroidConfig, withAndroidManifest, withDangerousMod } = require("expo/config-plugins");

const CONFIG = `<?xml version="1.0" encoding="utf-8"?>
<network-security-config>
  <domain-config cleartextTrafficPermitted="true">
    <domain includeSubdomains="false">127.0.0.1</domain>
    <domain includeSubdomains="false">localhost</domain>
  </domain-config>
</network-security-config>
`;

module.exports = (config) =>
  withDangerousMod(
    withAndroidManifest(config, (c) => {
      const app = AndroidConfig.Manifest.getMainApplicationOrThrow(c.modResults);
      app.$["android:networkSecurityConfig"] = "@xml/srd_network";
      return c;
    }),
    [
      "android",
      (c) => {
        const folder = join(c.modRequest.platformProjectRoot, "app/src/main/res/xml");
        mkdirSync(folder, { recursive: true });
        writeFileSync(join(folder, "srd_network.xml"), CONFIG);
        return c;
      },
    ],
  );
