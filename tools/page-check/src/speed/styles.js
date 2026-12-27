// A page with a style sheet of ordinary size.
//# set up
var css = "", root = document.getElementById("root");
for (let i = 0; i < 300; i++)
  css += `.c${i} { margin: ${i}px; color: #123; } .list li.c${i} > .x { padding: 1px 2px } `;
css += "body { font: 16px/1.4 serif } li { display: list-item } .off { display: none } .list .on b { font-weight: bold }";
document.head.appendChild(document.createElement("style")).textContent = css;
var html = "";
for (let i = 0; i < 2000; i++) html += `<li class="c${i % 300}"><span class="x">a</span><b>b</b></li>`;
root.innerHTML = `<ul class="list">${html}</ul>`;
var items = root.firstChild.children;
//# getComputedStyle of one element
getComputedStyle(items[5]).display;
//# getComputedStyle of 2,000 elements
for (const e of items) getComputedStyle(e).marginTop;
//# 1,000 changes nobody asks about
for (let i = 0; i < 1000; i++) items[i].className = "on";
//# 100 changes, each followed by a question
for (let i = 0; i < 100; i++) { items[i].className = i & 1 ? "off" : "c1"; getComputedStyle(items[i]).display; }
//# 100 questions about lengths of all kinds
for (let i = 0; i < 100; i++) { const s = getComputedStyle(items[i]); s.width; s.height; s.fontSize; s.getPropertyValue("line-height"); }
//# a rule added and a question
document.styleSheets[0].insertRule(".x { color: red }", 0);
getComputedStyle(items[7].firstChild).color;
