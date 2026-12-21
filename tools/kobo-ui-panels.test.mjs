import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { accountFields, appTool, panels, padSlots } from "../crates/kobo-cli/src/ui/page/panels.mjs";

test("every app action has one fixed operation and the Swift panel ids have a browser destination", () => {
  const source = readFileSync(new URL("../crates/kobo-cli/src/ui/api/panels.rs", import.meta.url), "utf8");
  const ids = panels.flatMap((panel) => (panel.tasks || []).map((task) => task.id));
  assert.equal(ids.length, new Set(ids).size);
  for (const id of ids) assert.ok(source.includes('"' + id + '" =>'), id);
  const native = readFileSync(
    new URL("../desktop/macos/Sources/CobaltKit/PanelWire.swift", import.meta.url),
    "utf8",
  )
    .split("public enum PanelApp:")[1]
    .split("public var id:")[0];
  const apps = [...native.matchAll(/case (\w+)(?: = "(\w+)")?/g)].map((match) => match[2] || match[1]);
  assert.ok(apps.length >= 18);
  for (const id of apps) assert.ok(appTool(id, [{ id: "readlater" }]), id);
  assert.equal(appTool("syncthing", []), "sync");
  assert.equal(appTool("readlater", [{ id: "readlater" }]), "accounts");
  assert.equal(appTool("unknown", []), null);
});

test("account fields follow the CLI and mask both Wallabag secrets", () => {
  assert.deepEqual(Object.keys(accountFields({})), ["token"]);
  assert.deepEqual(Object.keys(accountFields({ server: true })), ["server", "token"]);
  const login = accountFields({ server: true, username: true, client: true });
  assert.deepEqual(Object.keys(login), ["server", "client", "secret", "username", "token"]);
  assert.equal(login.secret.type, "password");
  assert.equal(login.token.type, "password");
});

test("Deck exposes fifteen slots and a single contiguous insertion point", () => {
  for (let filled = 0; filled <= 15; filled++) {
    const pads = padSlots({ keys: Array.from({ length: filled }, () => ({ label: "Pad" })) });
    assert.equal(pads.length, 15);
    assert.deepEqual(
      pads.filter((p) => p.available && !p.key).map((p) => p.pad),
      filled < 15 ? [filled + 1] : [],
    );
  }
});
