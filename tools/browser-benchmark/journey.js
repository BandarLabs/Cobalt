// Shared DOM observations, evaluated by Chrome and page-check use.
({
  find(name) { return document.querySelector(name); },
  hit(x,y) { return document.elementFromPoint(x,y); },
  under(x,y) {
    const el = this.hit(x,y);
    const a = el && el.closest("a[href]");
    return a ? a.href : el ? el.tagName : "";
  },
  place(name) {
    const e = this.find(name);
    if (!e) return "missing";
    const r = e.getClientRects()[0];
    if (!r) return "hidden";
    return [r.x+r.width/2, r.y+r.height/2, r.width, r.height].join(" ");
  },
  look() {
    const root = document.body || document.documentElement;
    const text = (root.innerText || "").replace(/\s+/g," ").trim();
    const visible = e => e.getClientRects().length && getComputedStyle(e).visibility !== "hidden";
    const links = Array.from(document.querySelectorAll("a[href]")).filter(visible);
    const target = links.find(e => /^https?:/.test(e.href) && e.innerText.trim());
    const items = selector => Array.from(root.querySelectorAll(selector)).filter(visible).length;
    return JSON.stringify({
      text: text.slice(0,150000), characters:text.length, links: links.length,
      first:target ? target.href : "", scroll:Math.round(scrollY),
      height:document.documentElement.scrollHeight, width:document.documentElement.scrollWidth,
      headings:items("h1,h2,h3"), tables:items("table"), code:items("pre,code"),
      media:items("img,svg,canvas"), math:items("math,.mwe-math-element"),
      fields:items("input,textarea,[contenteditable=true]"), labels:items("label"),
      footnotes:items("sup a"), list:items("li"), captions:items("figcaption,caption"),
      typed: Array.from(root.querySelectorAll("input")).some(e => e.value === "browse test"),
      focused:document.activeElement && document.activeElement.tagName
    });
  }
})
