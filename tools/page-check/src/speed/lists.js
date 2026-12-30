// Lists of 1,000 and 10,000 elements, made and changed in the usual ways.
//# createElement, 1,000 rows of 4 elements
var root = document.getElementById("root");
function rows(n) {
  const list = document.createElement("ul");
  for (let i = 0; i < n; i++) {
    const row = document.createElement("li");
    row.className = "row";
    row.setAttribute("data-id", i);
    const label = document.createElement("label");
    label.textContent = "Row " + i;
    const box = document.createElement("input");
    box.type = "checkbox";
    const button = document.createElement("button");
    button.className = "destroy";
    row.appendChild(box);
    row.appendChild(label);
    row.appendChild(button);
    list.appendChild(row);
  }
  root.appendChild(list);
  return list;
}
var small = rows(1000);
//# createElement, 10,000 rows of 4 elements
var big = rows(10000);
//# class changes on 10,000 rows
for (let e = big.firstChild; e; e = e.nextSibling) e.className = "row odd";
//# classList.toggle on 10,000 rows
for (const e of big.children) e.classList.toggle("done");
//# text changes in 10,000 rows
for (let e = big.firstChild; e; e = e.nextSibling) e.childNodes[1].firstChild.data = "Changed";
//# textContent changes in 10,000 rows
for (let e = big.firstChild; e; e = e.nextSibling) e.childNodes[1].textContent = "Again";
//# every tenth row removed and put at the end
for (const e of [...big.children].filter((_, i) => i % 10 == 0)) big.appendChild(e);
//# 10,000 rows removed one by one
while (big.firstChild) big.removeChild(big.firstChild);
//# innerHTML, 1,000 rows
var html = n => Array.from({ length: n }, (_, i) =>
  `<li class="row" data-id="${i}"><input type="checkbox"><label>Row ${i}</label><button class="destroy"></button></li>`).join("");
small.innerHTML = html(1000);
//# innerHTML, 10,000 rows
big.innerHTML = html(10000);
//# innerHTML = "" on 10,000 rows
big.innerHTML = "";
//# cloneNode of a template, 10,000 rows
var t = document.createElement("template");
t.innerHTML = html(1);
for (let i = 0; i < 10000; i++) {
  const row = t.content.firstChild.cloneNode(true);
  row.children[1].textContent = "Row " + i;
  big.append(row);
}
//# insertBefore the first, 10,000 rows
for (let i = 0; i < 10000; i++) big.insertBefore(document.createElement("li"), big.firstChild);
//# replaceChildren with 10,000 text nodes
big.replaceChildren(...Array.from({ length: 10000 }, (_, i) => "t" + i));
//# innerHTML read of 1,000 rows
small.innerHTML.length;
