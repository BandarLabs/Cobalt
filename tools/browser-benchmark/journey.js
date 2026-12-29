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
  look(step) {
    const scroll = Math.round(scrollY);
    // A turn or a tap does not require rebuilding and serializing a novel's
    // whole innerText or measuring every link a second time.
    if (step) {
      if (step.startsWith("fill ")) {
        const [selector, value] = step.slice(5).split(" => ");
        const e = this.find(selector);
        return JSON.stringify({scroll, focused: !!e && e === document.activeElement,
          typed: !!e && e.value === value});
      }
      return JSON.stringify({scroll});
    }
    const root = document.body || document.documentElement;
    const text = (root.innerText || "").replace(/\s+/g," ").trim();
    const visible = e => e.getClientRects().length && getComputedStyle(e).visibility !== "hidden";
    const items = selector => Array.from(root.querySelectorAll(selector)).filter(visible).length;
    const media = Array.from(root.querySelectorAll("img,svg,canvas")).filter(visible);
    const onscreen = media.filter(e => {
      const r = e.getBoundingClientRect();
      return r.width > 0 && r.height > 0 && r.right > 0 && r.bottom > 0 &&
             r.left < innerWidth && r.top < innerHeight;
    });
    return JSON.stringify({
      text: text.slice(0,150000), characters:text.length, links:items("a[href]"), scroll,
      height:document.documentElement.scrollHeight, width:document.documentElement.scrollWidth,
      headings:items("h1,h2,h3"), tables:items("table"), code:items("pre,code"),
      media:media.length, math:items("math,.mwe-math-element"),
      loaded_images:onscreen.filter(e => e.localName === "img" && e.complete && e.naturalWidth > 0).length,
      canvases:onscreen.filter(e => e.localName === "canvas" && e.width && e.height).length,
      alerts:items('[role="alert"]'),
      consent_ui:items('form[action*="consent"],iframe[src*="consent"]'),
      fields:items("input,textarea,[contenteditable=true]"), labels:items("label"),
      footnotes:items("sup a"), list:items("li"), captions:items("figcaption,caption")
    });
  }
})
