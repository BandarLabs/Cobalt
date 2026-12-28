import test from "node:test";
import assert from "node:assert/strict";
import { selectionUpload } from "../crates/kobo-cli/src/ui/page/panels.mjs";

const file = (name, contents) => Object.assign(new Blob([contents]), { name });
const target = { app: "frame", reader: "Clara + BW", title: " Family & Friends ", fit: "pad" };

test("an album preview and send use identical bytes, options and reader", async () => {
  const files = [file("雪.jpg", "a\nb"), file("2.png", new Uint8Array([0, 255]))];
  const preview = selectionUpload(files, { ...target, plan: true, replace: true });
  const push = selectionUpload(files, { ...target, replace: true });
  assert.deepEqual(Object.fromEntries(preview.query), {
    app: "frame", reader: target.reader, batch: "1", plan: "1", replace: "1", album: "Family & Friends", fit: "pad",
  });
  preview.query.set("plan", "0");
  assert.equal(preview.query.toString(), push.query.toString());
  const bytes = Buffer.from(await preview.body.arrayBuffer());
  assert.deepEqual(bytes, Buffer.from(await push.body.arrayBuffer()));
  assert.deepEqual(bytes, Buffer.concat([Buffer.from('[["雪.jpg",3],["2.png",2]]\na\nb'), Buffer.from([0, 255])]));
});

test("Music Stand keeps page images together, adds by default and refuses ambiguous selections", () => {
  const options = { ...target, app: "musicstand", title: " Sonatas " };
  const image = file("page.png", "x");
  const { query } = selectionUpload([image, file("Prelude.pdf", "pdf")], options);
  assert.deepEqual(Object.fromEntries(query), {
    app: "musicstand", reader: target.reader, batch: "1", plan: "0", replace: "0", score: "Sonatas",
  });
  assert.throws(() => selectionUpload([image, image], options), /unique names/);
  assert.throws(() => selectionUpload([file("scan.png", "")], options), /empty/);
  assert.throws(() => selectionUpload(Array(513).fill(image), options), /512/);
  assert.throws(() => selectionUpload([file("雪".repeat(23000) + ".png", "x")], options), /shorten/);
});

test("wallpaper selections carry only reader and upload options", () => {
  const wallpapers = { app: "wallpaper", reader: target.reader };
  const { query } = selectionUpload([file("sky.jpg", "1"), file("lake.PNG", "2")], wallpapers);
  assert.deepEqual(Object.fromEntries(query), {
    app: "wallpaper", reader: target.reader, batch: "1", plan: "0", replace: "0",
  });
  assert.throws(() => selectionUpload([file("book.pdf", "3")], wallpapers), /JPEG or PNG/);
});
