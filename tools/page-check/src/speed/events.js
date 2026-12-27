// Events that bubble through some levels.
//# set up
var at = document.getElementById("root"), n = 0;
for (let i = 0; i < 10; i++) at = at.appendChild(document.createElement("div"));
//# 10,000 events nobody listens to
for (let i = 0; i < 10000; i++) at.dispatchEvent(new Event("quiet", { bubbles: true }));
//# 10,000 events with one listener at the top
document.addEventListener("loud", () => n++);
for (let i = 0; i < 10000; i++) at.dispatchEvent(new Event("loud", { bubbles: true }));
//# 10,000 mouse events with a listener at each level
for (let e = at; e; e = e.parentElement) e.addEventListener("click", ev => { n += ev.clientX; });
for (let i = 0; i < 10000; i++) at.dispatchEvent(new MouseEvent("click", { bubbles: true, clientX: 1 }));
//# 1,000 click()
for (let i = 0; i < 1000; i++) at.click();
//# 10,000 addEventListener and removeEventListener
var f = () => {};
for (let i = 0; i < 10000; i++) { at.addEventListener("x", f); at.removeEventListener("x", f); }
//# 10,000 custom events with detail
for (let i = 0; i < 10000; i++) at.dispatchEvent(new CustomEvent("mine", { detail: { i } }));
//# 10,000 timers
for (let i = 0; i < 10000; i++) setTimeout(() => n++, 0);
//# 10,000 microtasks
for (let i = 0; i < 10000; i++) queueMicrotask(() => n++);
