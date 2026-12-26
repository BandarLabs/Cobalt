// The same list drawn from a template.
//# start
Vue.createApp({
  data: () => ({ todos: [], text: "" }),
  computed: { left() { return this.todos.filter(t => !t.done).length; } },
  methods: {
    add() { this.todos.push({ id: this.todos.length, title: this.text, done: false }); this.text = ""; },
    remove(t) { this.todos.splice(this.todos.indexOf(t), 1); },
  },
  template: `<section class="todoapp"><header class="header"><h1>todos</h1>
<input class="new-todo" v-model="text" @keyup.enter="add"></header>
<ul class="todo-list"><li v-for="t in todos" :key="t.id" :class="{ completed: t.done }"><div class="view">
<input class="toggle" type="checkbox" v-model="t.done"><label>{{ t.title }}</label>
<button class="destroy" @click="remove(t)"></button></div></li></ul>
<footer>{{ left }} items left</footer></section>`,
}).mount("#root");
//# add 100
(async () => {
  const box = document.querySelector(".new-todo");
  for (let i = 0; i < 100; i++) {
    box.value = "Something to do " + i;
    box.dispatchEvent(new Event("input", { bubbles: true }));
    box.dispatchEvent(new KeyboardEvent("keyup", { key: "Enter", bubbles: true }));
    await Vue.nextTick();
  }
  if (document.querySelectorAll(".toggle").length !== 100) throw Error("not added");
})();
//# tick 100
(async () => {
  for (const e of document.querySelectorAll(".toggle")) { e.click(); await Vue.nextTick(); }
  if (document.querySelectorAll(".completed").length !== 100) throw Error("not ticked");
})();
//# delete 100
(async () => {
  for (let i = 0; i < 100; i++) { document.querySelector(".destroy").click(); await Vue.nextTick(); }
  if (document.querySelector(".destroy")) throw Error("not deleted");
})();
