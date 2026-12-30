// Each expression has a known answer. A missing API fails only that check.
const checks = {
  "viewport": () => innerWidth === 536 && innerHeight === 635 && devicePixelRatio === 2,
  "external CSS": () => getComputedStyle(document.body).color === "rgb(18, 52, 86)",
  "external SVG": () => document.images[0].naturalWidth === 13 && document.images[0].naturalHeight === 7,
  "media + calc": () => document.querySelector("h1").getBoundingClientRect().left === 20,
  "grid tracks": () => aligned("#grid"),
  "flex gap": () => aligned("#flex"),
  "container query": () => document.querySelector("#query > div").offsetHeight === 23,
  "hit testing": () => {
    const r = document.querySelector("a").getBoundingClientRect();
    return document.elementFromPoint(r.left + 2, r.top + 2).tagName === "A";
  },
  "table repair": () => document.querySelectorAll("tbody > tr > td").length === 2,
  "relative URL": () => document.querySelector("a").href === new URL("#last", location.href).href,
  "RTL": () => getComputedStyle(document.querySelector("p")).direction === "rtl",
  "Unicode": () => document.querySelector("p").textContent.normalize() === "سلام १२ 日本語 café",
  "grapheme clusters": () => [...new Intl.Segmenter("en").segment("a\u0301b")].length === 2,
  "labels": () => document.querySelector("label").control === document.querySelector("#q"),
  "successful controls": () => new URLSearchParams(new FormData(document.forms[0])).toString() === "q=a+b&q=c",
  "focus": () => {
    const q = document.querySelector("#q");
    q.focus();
    return document.activeElement === q;
  },
  "event dispatch": () => {
    let n = 0;
    const b = document.querySelector("button");
    b.addEventListener("click", () => n++, {once:true});
    b.click(); b.click();
    return n === 1;
  },
  "shadow DOM": () => {
    const host = document.createElement("div");
    host.attachShadow({mode:"open"}).innerHTML = "<b>text</b>";
    return host.shadowRoot.textContent === "text" && host.textContent === "";
  },
  "local storage": () => {
    localStorage.setItem("sample", "one");
    const value = localStorage.getItem("sample");
    localStorage.removeItem("sample");
    return value === "one" && localStorage.getItem("sample") === null;
  },
  "canvas": () => {
    const c = document.createElement("canvas").getContext("2d");
    c.fillStyle = "red"; c.fillRect(0, 0, 1, 1);
    return c.getImageData(0, 0, 1, 1).data[0] === 255;
  },
  "WebAssembly": () => WebAssembly.validate(new Uint8Array([0,97,115,109,1,0,0,0])),
  "promise before timer": () => ready,
  "DOM reflow": () => {
    document.querySelector("#grid").style.width = "250px";
    return document.querySelector("#grid > div").offsetWidth === 120;
  }
};
function aligned(parent) {
  const [a, b] = document.querySelectorAll(parent + " > div");
  return a.offsetWidth === 100 && b.offsetWidth === 100 && b.offsetLeft - a.offsetLeft === 110;
}
let ready = false;
addEventListener("load", () => {
  Promise.resolve().then(() => { ready = true; });
  setTimeout(() => {
    document.title = "RESULT-" + Object.values(checks).map(check => {
      try { return check() ? "1" : "0"; } catch { return "E"; }
    }).join("");
  }, 0);
});
