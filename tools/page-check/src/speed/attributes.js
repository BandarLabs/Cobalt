// Attributes and the properties that stand for them.
//# set up
var root = document.getElementById("root");
var a = document.createElement("a"), box = document.createElement("input");
root.append(a, box);
//# 100,000 reads of nodeType and tagName
for (let i = 0; i < 50000; i++) { a.nodeType; a.tagName; }
//# 100,000 reads of parentNode and nextSibling
for (let i = 0; i < 50000; i++) { a.parentNode; a.nextSibling; }
//# 50,000 className written and read
for (let i = 0; i < 25000; i++) { a.className = i & 1 ? "a" : "b"; a.className; }
//# 50,000 setAttribute and getAttribute
for (let i = 0; i < 25000; i++) { a.setAttribute("title", "t"); a.getAttribute("title"); }
//# 50,000 setAttribute of ever new values
for (let i = 0; i < 50000; i++) a.setAttribute("title", i);
//# 20,000 hidden, id and tabIndex
for (let i = 0; i < 10000; i++) { a.hidden = !a.hidden; a.id = "x"; a.tabIndex = i; }
//# 20,000 value and checked of an input
for (let i = 0; i < 10000; i++) { box.value = "v" + i; box.checked = !box.checked; }
//# 20,000 dataset
for (let i = 0; i < 10000; i++) { a.dataset.k = i; a.dataset.k; }
//# 20,000 expando properties
for (let i = 0; i < 20000; i++) { a._x = i; a._x; }
//# 10,000 style.width
for (let i = 0; i < 10000; i++) a.style.width = i + "px";
//# 2,000 href read
a.href = "/a/b?c#d";
for (let i = 0; i < 2000; i++) a.href;
//# 10,000 setAttribute with a MutationObserver
var seen = 0;
new MutationObserver(l => seen += l.length).observe(root, { attributes: true, subtree: true });
for (let i = 0; i < 10000; i++) a.setAttribute("title", i);
