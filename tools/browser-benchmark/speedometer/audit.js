window.addEventListener('DOMContentLoaded', () => {
    const client = globalThis.benchmarkClient;
    const progress = client.didRunTest;
    const seen = globalThis.observations = {};
    client.didRunTest = function (suite, step) {
        progress.call(this, suite, step);
        if (!suite.name.startsWith("TodoMVC-")) return;
        const page = document.querySelector("iframe.test-runner").contentDocument;
        let total = 0, checked = 0;
        function visit(root) {
            for (const box of root.querySelectorAll(".toggle, .toggle-todo-input")) {
                total++;
                if (box.checked) checked++;
            }
            for (const element of root.querySelectorAll("*")) {
                if (element.shadowRoot) visit(element.shadowRoot);
            }
        }
        visit(page);
        (seen[suite.name] ??= []).push([step.name,total,checked]);
    };
});
