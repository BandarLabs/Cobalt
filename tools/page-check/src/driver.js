// What tests use to act like a person: clicks, keys and the like. There is no
// layout here, so an element is hit because the test names it, not because it
// is at some place.
(function () {
  "use strict";
  const KEYS = {
    "\uE000": ["Unidentified", ""], "\uE001": ["Cancel", ""], "\uE002": ["Help", "Help"],
    "\uE003": ["Backspace", "Backspace"], "\uE004": ["Tab", "Tab"], "\uE005": ["Clear", ""],
    "\uE006": ["Enter", "Enter"], "\uE007": ["Enter", "Enter"],
    "\uE008": ["Shift", "ShiftLeft", 1], "\uE009": ["Control", "ControlLeft", 1],
    "\uE00A": ["Alt", "AltLeft", 1], "\uE00B": ["Pause", ""], "\uE00C": ["Escape", "Escape"],
    "\uE00D": [" ", "Space"], "\uE00E": ["PageUp", "PageUp"], "\uE00F": ["PageDown", "PageDown"],
    "\uE010": ["End", "End"], "\uE011": ["Home", "Home"], "\uE012": ["ArrowLeft", "ArrowLeft"],
    "\uE013": ["ArrowUp", "ArrowUp"], "\uE014": ["ArrowRight", "ArrowRight"],
    "\uE015": ["ArrowDown", "ArrowDown"], "\uE016": ["Insert", "Insert"],
    "\uE017": ["Delete", "Delete"], "\uE018": [";", "Semicolon"], "\uE019": ["=", "Equal"],
    "\uE031": ["F1", "F1"], "\uE032": ["F2", "F2"], "\uE033": ["F3", "F3"], "\uE034": ["F4", "F4"],
    "\uE035": ["F5", "F5"], "\uE036": ["F6", "F6"], "\uE037": ["F7", "F7"], "\uE038": ["F8", "F8"],
    "\uE039": ["F9", "F9"], "\uE03A": ["F10", "F10"], "\uE03B": ["F11", "F11"], "\uE03C": ["F12", "F12"],
    "\uE03D": ["Meta", "MetaLeft", 1], "\uE050": ["Shift", "ShiftRight", 2],
    "\uE051": ["Control", "ControlRight", 2], "\uE052": ["Alt", "AltRight", 2],
    "\uE053": ["Meta", "MetaRight", 2],
  };
  for (let i = 0; i < 10; i++) {
    KEYS[String.fromCharCode(0xE01A + i)] = [String(i), "Numpad" + i, 3];
  }
  const HELD = ["Shift", "Control", "Alt", "Meta"];
  const act = window.__act;
  delete window.__act;
  const wait = (ms) => new Promise((done) => setTimeout(done, ms));
  const frame = () => new Promise((done) => requestAnimationFrame(() => done()));

  function middle(element) {
    const r = element.getClientRects ? element.getClientRects()[0] : null;
    const half = (a, b) => Math.floor((a + b) / 2);
    return r ? [half(r.left, r.right), half(r.top, r.bottom)] : [0, 0];
  }
  function key(c, shift) {
    const k = KEYS[c];
    if (k) return [k[0], k[1], k[2] || 0];
    return [shift && c.length === 1 ? c.toUpperCase() : c, null, 0];
  }
  async function click(element) {
    if (!element.isConnected) throw new Error("element not interactable");
    const [x, y] = middle(element);
    await act("click", element, x, y);
    await frame();
  }
  async function sendKeys(element, keys) {
    if (document.activeElement !== element) {
      await act("focus", element);
    }
    const held = [];
    for (const c of keys) {
      const k = key(c, held.some((h) => h[0] === "Shift"));
      if (HELD.includes(k[0])) {
        const at = held.findIndex((h) => h[0] === k[0]);
        if (at < 0) {
          held.push(k);
          await act("keydown", ...k);
        } else {
          held.splice(at, 1);
          await act("keyup", ...k);
        }
        continue;
      }
      await act("keydown", ...k);
      await act("keyup", ...k);
    }
    for (const k of held.reverse()) await act("keyup", ...k);
    await frame();
  }

  // What each source of actions was doing last, by its name.
  const sources = new Map();
  const down = new Map();
  async function pointerAction(source, a) {
    const kind = (source.parameters && source.parameters.pointerType) || "mouse";
    let s = sources.get(source.id);
    if (!s || s.kind !== kind) {
      s = { kind, x: 0, y: 0, under: null, id: null };
      if (kind !== "touch") s.id = await act("pointer", kind);
      sources.set(source.id, s);
    }
    if (a.type === "pointerMove") {
      let x = a.x || 0, y = a.y || 0;
      if (a.origin === "pointer") {
        x += s.x;
        y += s.y;
      } else if (a.origin && a.origin !== "viewport") {
        const at = middle(a.origin);
        x += at[0];
        y += at[1];
        s.under = a.origin;
      } else {
        const hit = document.elementFromPoint ? document.elementFromPoint(x, y) : null;
        s.under = hit || document.documentElement;
      }
      s.x = x;
      s.y = y;
      if (s.id !== null) await act("move", s.id, s.under, x, y);
    } else if (a.type === "pointerDown") {
      if (s.id === null) {
        s.id = await act("pointer", kind);
        await act("move", s.id, s.under, s.x, s.y);
      }
      await act("down", s.id, a.button || 0);
    } else if (a.type === "pointerUp") {
      if (s.id === null) return;
      await act("up", s.id, a.button || 0);
      if (kind === "touch") {
        await act("drop", s.id);
        s.id = null;
      }
    } else if (a.type === "pointerCancel" && s.id !== null) {
      await act("cancel", s.id);
    }
  }
  async function actionSequence(actions) {
    const ticks = Math.max(0, ...actions.map((s) => s.actions.length));
    for (let i = 0; i < ticks; i++) {
      let long = 0;
      for (const source of actions) {
        const a = source.actions[i];
        if (!a) continue;
        long = Math.max(long, a.duration || 0);
        if (a.type === "pause") continue;
        if (source.type === "pointer") {
          await pointerAction(source, a);
        } else if (source.type === "key") {
          let k = key(a.value, down.has("Shift"));
          if (a.type === "keyDown") {
            down.set(k[0], k);
            await act("keydown", ...k);
          } else {
            down.delete(k[0]);
            await act("keyup", ...k);
          }
        } else if (source.type === "wheel" && a.type === "scroll") {
          let under = a.origin && a.origin !== "viewport" ? a.origin : null;
          const from = under ? middle(under) : [0, 0];
          const at = [from[0] + (a.x || 0), from[1] + (a.y || 0)];
          under = under || document.documentElement;
          await act("wheel", under, at[0], at[1], a.deltaX || 0, a.deltaY || 0);
        }
      }
      if (long > 0) await wait(long);
    }
    await frame();
  }

  // One thing after the other, though tests do not always wait for the first.
  let last = Promise.resolve();
  const inTurn = (f) => function (...args) {
    const mine = last.then(() => f(...args));
    last = mine.catch(() => {});
    return mine;
  };

  const driver = window.test_driver, inner = window.test_driver_internal;
  if (!driver || !inner) return;
  inner.in_automation = true;
  // These two look for the element on the screen first, which cannot be done.
  driver.click = inTurn(click);
  driver.send_keys = inTurn(sendKeys);
  driver.delete_all_cookies = inTurn(async () => {
    await fetch("/resources/testdriver-vendor.js?forget", { mode: "no-cors" });
  });
  inner.get_all_cookies = () => act("cookies");
  inner.get_named_cookie = async (name) => {
    const all = await inner.get_all_cookies();
    return all.find((c) => c.name === name) || null;
  };
  inner.set_permission = inTurn(async ({ descriptor, state }) => {
    await act("permission", descriptor.name, state);
  });
  inner.get_computed_label = (element) => act("label", element);
  inner.get_computed_role = (element) => act("role", element);
  inner.generate_test_report = (message) => act("report", message);
  inner.click = driver.click;
  inner.send_keys = driver.send_keys;
  inner.action_sequence = inTurn(actionSequence);
})();
