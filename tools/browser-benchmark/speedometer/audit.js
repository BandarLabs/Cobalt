// Only injected on the separate, untimed pass. Keep observations small
// enough to return through the same title channel on both engines.
window.addEventListener('DOMContentLoaded', () => {
    const client = globalThis.benchmarkClient;
    const progress = client.didRunTest;
    const seen = globalThis.observations = {};

    function todos(page) {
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
        return [total, checked];
    }

    function pixels(canvas, state) {
        const {width, height} = canvas;
        const bytes = canvas.getContext("2d").getImageData(0, 0, width, height).data;
        // Sample every seventeenth pixel. Different fonts and antialiasing
        // change the sums. Compare transitions within each engine.
        let filled = 0, sum = 0;
        let inside = 0, dark = 0, white = 0, text = 0;
        const bounds = state?.box;
        const scale = state?.chart[2];
        const label = state?.label;
        for (let i = 0; i < bytes.length; i += 68) {
            if (bytes[i+3]) filled++;
            sum += bytes[i] + bytes[i+1] + bytes[i+2] + bytes[i+3];
            if (!bounds) continue;
            const x = (i / 4 % width + 0.5) / scale;
            const y = (Math.floor(i / 4 / width) + 0.5) / scale;
            if (x < bounds[0] || y < bounds[1] || x >= bounds[0] + bounds[2] || y >= bounds[1] + bounds[3])
                continue;
            inside++;
            if (bytes[i+3] < 180) continue;
            if (Math.max(bytes[i], bytes[i+1], bytes[i+2]) < 70) dark++;
            if (Math.min(bytes[i], bytes[i+1], bytes[i+2]) > 180) {
                white++;
                if (label && x >= label[1] && x < label[1] + label[3] && Math.abs(y - label[2]) < 7) text++;
            }
        }
        if (bounds) state.samples = {inside, dark, white, text};
        return state ? [width, height, filled, sum, state] : [width, height, filled, sum];
    }

    function observe(page, name, step) {
        const find = selector => page.querySelector(selector);
        const count = selector => page.querySelectorAll(selector).length;
        if (name.startsWith("TodoMVC-")) return todos(page);
        if (name.startsWith("NewsSite-"))
            return [page.location.hash, find("main").textContent.trim().slice(0, 24), count("article")];
        switch (name) {
        case "Editor-CodeMirror":
            return [find(".cm-content").textContent.length, count(".cm-line span")];
        case "Editor-TipTap":
            return [find(".ProseMirror").textContent.length, count(".ProseMirror strong")];
        case "Charts-observable-plot":
            return [count("svg rect"), count("svg circle")];
        case "React-Stockcharts-SVG":
            return [count("svg rect"), count("svg path")];
        case "Charts-chartjs":
            return pixels(find("canvas"), page.defaultView.chartAudit(step));
        case "Perf-Dashboard":
            return pixels(page.defaultView.getChartCanvas());
        default:
            throw Error("Unexpected suite " + name);
        }
    }

    client.didRunTest = function (suite, step) {
        progress.call(this, suite, step);
        const rows = seen[suite.name] ??= [];
        try {
            const page = document.querySelector("iframe.test-runner").contentDocument;
            rows.push([step.name, ...observe(page, suite.name, step.name)]);
        } catch (error) {
            rows.push([step.name, "observation failed", String(error)]);
        }
    };
});
