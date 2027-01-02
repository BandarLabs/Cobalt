import assert from "node:assert/strict";
import test from "node:test";
import { collectRegistry } from "./app-registry.mjs";
import { requiredHost } from "./companion-versions.mjs";

test("every Store setup command has a host release", () => {
  const registry = collectRegistry();
  assert.doesNotThrow(() => requiredHost(registry.apps));
  assert.equal(requiredHost(registry.apps.filter(app => app.id === "stash")), "0.3.83");
});

test("a new CLI command must ship before its Store setup", () => {
  const app = (command, version = "0.3.82") => ({
    id: "reader", minimum_cobalt_version: version, setup: { steps: [{ command }] }
  });
  assert.throws(() => requiredHost([app("kobo stash sync DIR")]), /needs Cobalt 0.3.83/);
  assert.throws(() => requiredHost([app("kobo stash import DIR")]), /record the first release/);
  assert.equal(requiredHost([app("kobo stash push DIR", "0.3.100")]), "0.3.83");
  assert.equal(requiredHost([app("kobo vault push DIR"), app("brew install poppler")]), null);
});

test("a send to an app known only by its manifest needs the release that reads manifests", () => {
  const app = (command, version) => ({
    id: "reader", minimum_cobalt_version: version, setup: { steps: [{ command }] }
  });
  assert.equal(requiredHost([app("kobo send FILE", "0.3.78")]), null);
  assert.equal(requiredHost([app("kobo send FILE --to books", "0.3.78")]), null);
  assert.throws(
    () => requiredHost([app("kobo send FILE --to chessbooks", "0.3.100")]),
    /kobo send --to needs Cobalt 0.3.102/
  );
  assert.equal(requiredHost([app("kobo send FILE --to chessbooks", "0.3.102")]), "0.3.102");
});
