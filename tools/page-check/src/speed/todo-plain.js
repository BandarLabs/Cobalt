// The to-do list that such comparisons use, without a library: the whole list
// is written anew at each change.
//# start
var root = document.getElementById("root");
root.innerHTML = `<section class="todoapp"><header class="header"><h1>todos</h1>
<input class="new-todo" placeholder="What needs to be done?" autofocus></header>
<section class="main"><input id="toggle-all" class="toggle-all" type="checkbox"><ul class="todo-list"></ul></section>
<footer class="footer"></footer></section>`;
var list = root.querySelector(".todo-list"), todos = [];
var show = () => {
  list.innerHTML = todos.map(t => `<li data-id="${t.id}" class="${t.done ? "completed" : ""}"><div class="view">
<input class="toggle" type="checkbox" ${t.done ? "checked" : ""}><label>${t.title}</label><button class="destroy"></button></div></li>`).join("");
  root.querySelector(".footer").textContent = todos.filter(t => !t.done).length + " items left";
};
root.querySelector(".new-todo").addEventListener("change", e => {
  todos.push({ id: todos.length, title: e.target.value, done: false });
  e.target.value = "";
  show();
});
list.addEventListener("click", e => {
  const id = +e.target.closest("li").dataset.id;
  if (e.target.matches(".toggle")) todos.find(t => t.id === id).done ^= 1;
  else if (e.target.matches(".destroy")) todos = todos.filter(t => t.id !== id);
  else return;
  show();
});
//# add 100
var box = document.querySelector(".new-todo");
for (let i = 0; i < 100; i++) {
  box.value = "Something to do " + i;
  box.dispatchEvent(new Event("change", { bubbles: true }));
}
//# tick 100
for (let i = 0; i < 100; i++) document.querySelectorAll(".toggle")[i].click();
//# delete 100
for (let i = 0; i < 100; i++) document.querySelector(".destroy").click();
