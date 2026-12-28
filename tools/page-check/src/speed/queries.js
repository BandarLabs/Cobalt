// Finding things among 10,000 elements.
//# set up
var root = document.getElementById("root");
root.innerHTML = Array.from({ length: 2500 }, (_, i) =>
  `<section class="s${i % 10} group"><p id="p${i}" class="a"><span class="x y">t</span><b data-k="${i}">u</b></p></section>`).join("");
//# 200 querySelectorAll by class
for (let i = 0; i < 200; i++) document.querySelectorAll(".x").length;
//# 200 querySelectorAll by three parts
for (let i = 0; i < 200; i++) document.querySelectorAll("section.s3 > p .y").length;
//# 200 querySelectorAll by attribute
for (let i = 0; i < 200; i++) document.querySelectorAll("b[data-k='77']").length;
//# 10,000 querySelector by id
for (let i = 0; i < 10000; i++) document.querySelector("#p" + (i % 2500));
//# 10,000 getElementById
for (let i = 0; i < 10000; i++) document.getElementById("p" + (i % 2500));
//# 10,000 querySelector in a small subtree
var first = root.firstChild;
for (let i = 0; i < 10000; i++) first.querySelector("b");
//# 10,000 closest
for (const e of document.querySelectorAll("b, span")) { e.closest(".group"); e.closest("section"); }
//# 10,000 matches
for (const e of document.querySelectorAll("b, span")) { e.matches(".x.y"); e.matches("p > b"); }
//# getElementsByClassName walked by index
var c = document.getElementsByClassName("x"), n = 0;
for (let i = 0; i < c.length; i++) n += c[i].nodeType;
//# children walked by index
var c = root.children, n = 0;
for (let i = 0; i < c.length; i++) n += c[i].nodeType;
//# childNodes walked by index
var c = root.childNodes, n = 0;
for (let i = 0; i < c.length; i++) n += c[i].nodeType;
//# getElementsByTagName walked by index while the tree changes
var c = document.getElementsByTagName("b"), n = 0;
for (let i = 0; i < 1000; i++) { c[i].textContent = "v"; n += c.length; }
//# the whole tree walked with firstChild and nextSibling, ten times
var walk = n => { let k = 1; for (let c = n.firstChild; c; c = c.nextSibling) k += walk(c); return k; };
for (let i = 0; i < 10; i++) walk(document);
//# a TreeWalker over it all
var w = document.createTreeWalker(document, NodeFilter.SHOW_ELEMENT), n = 0;
while (w.nextNode()) n++;
