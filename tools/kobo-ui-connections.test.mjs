import test from "node:test";
import assert from "node:assert/strict";
import { panels, tasksForComputer } from "../crates/kobo-cli/src/ui/page/panels.mjs";

const tasks = (id, computer) => tasksForComputer(panels.find((panel) => panel.id === id).tasks, computer);
const find = (tasks, id) => tasks.find((task) => task.id === id);

test("Mirror offers exclusion controls everywhere and the OCR model only where supported", () => {
  for (const os of ["windows", "macos", "linux"]) {
    const list = tasks("mirror", { os, mirror_ocr: false });
    assert.ok(find(list, "mirror-list"));
    assert.equal(find(list, "mirror-never").fields.application.label, "App name");
    assert.ok(find(list, "mirror-allow").warning);
    assert.ok(!list.some((task) => task.id.startsWith("mirror-ocr")));
  }
  const list = tasks("mirror", { os: "macos", mirror_ocr: true });
  assert.ok(find(list, "mirror-ocr"));
  assert.ok(find(list, "mirror-ocr-get").warning);
  assert.ok(find(list, "mirror-ocr-remove").warning);
  assert.match(find(list, "mirror-on").hint, /Accessibility/);
});

test("Mirror's direct PDF input follows host support without changing the shared registry", () => {
  const file = (os) => find(tasks("mirror", { os }), "mirror-file");
  assert.ok(!file("windows").fields.file.accept.includes(".pdf"));
  assert.match(file("windows").hint, /Books/);
  assert.match(file("linux").hint, /poppler/);
  assert.ok(file("linux").fields.file.accept.includes(".pdf"));
  assert.ok(file("macos").fields.file.accept.includes(".pdf"));
});

test("Sidekick login actions are specific to the available login service", () => {
  for (const os of ["windows", "macos", "linux"]) {
    const list = tasks("sidekick", { os });
    assert.ok(find(list, "keeper-status"));
    for (const action of ["keeper-on", "keeper-off"]) {
      assert.equal(Boolean(find(list, action)?.warning), os !== "windows");
    }
  }
});
