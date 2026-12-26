// The same list drawn by components.
//# start
var h = React.createElement;
var Item = React.memo(({ todo, toggle, remove }) =>
  h("li", { className: todo.done ? "completed" : "" },
    h("div", { className: "view" },
      h("input", { className: "toggle", type: "checkbox", checked: todo.done, onChange: () => toggle(todo.id) }),
      h("label", null, todo.title),
      h("button", { className: "destroy", onClick: () => remove(todo.id) }))));
var App = () => {
  const [todos, set] = React.useState([]);
  const [text, setText] = React.useState("");
  const toggle = React.useCallback(id => set(l => l.map(t => t.id === id ? { ...t, done: !t.done } : t)), []);
  const remove = React.useCallback(id => set(l => l.filter(t => t.id !== id)), []);
  const key = e => {
    if (e.key !== "Enter") return;
    set(l => [...l, { id: l.length, title: text, done: false }]);
    setText("");
  };
  return h("section", { className: "todoapp" },
    h("header", { className: "header" }, h("h1", null, "todos"),
      h("input", { className: "new-todo", value: text, onChange: e => setText(e.target.value), onKeyDown: key })),
    h("ul", { className: "todo-list" }, todos.map(t => h(Item, { key: t.id, todo: t, toggle, remove }))),
    h("footer", null, todos.filter(t => !t.done).length, " items left"));
};
ReactDOM.createRoot(document.getElementById("root")).render(h(App));
//# add 100
var box = document.querySelector(".new-todo");
var write = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set;
for (let i = 0; i < 100; i++) {
  write.call(box, "Something to do " + i);
  box.dispatchEvent(new Event("input", { bubbles: true }));
  ReactDOM.flushSync();
  box.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
  ReactDOM.flushSync();
}
if (document.querySelectorAll(".toggle").length !== 100) throw Error("not added");
//# tick 100
for (const e of document.querySelectorAll(".toggle")) { e.click(); ReactDOM.flushSync(); }
if (document.querySelectorAll(".completed").length !== 100) throw Error("not ticked");
//# delete 100
for (let i = 0; i < 100; i++) { document.querySelector(".destroy").click(); ReactDOM.flushSync(); }
if (document.querySelector(".destroy")) throw Error("not deleted");
