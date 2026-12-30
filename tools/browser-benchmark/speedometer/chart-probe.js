// Appended to the verified chart module in untimed modes only. The runner
// clicks its original buttons and dispatches its original mousemove. Observe
// the same Chart instance without synthesizing a new selection or redraw.
let auditMove = null;
let auditLabels = [];
ROOT.addEventListener("mousemove", event => {
    auditMove = event;
});
globalThis.chartAudit = step => {
    const chart = currentChart;
    const model = chart.tooltip;
    const point = chart.getDatasetMeta(0).data[2426];
    const active = (model.dataPoints || []).map(item => item.dataIndex);
    const index = active.indexOf(2426);
    const target = index < 0 ? null : model.body[index].lines.join(" ");
    const snapshot = {
        chart: [chart.width, chart.height, chart.currentDevicePixelRatio],
        area: [chart.chartArea.left, chart.chartArea.top, chart.chartArea.right, chart.chartArea.bottom],
        point: [point.x, point.y],
        opaque: opaqueCheckBox.checked,
        opacity: model.opacity,
        active,
        target,
    };
    if (step === "Draw scatter") {
        // Record the actual text and its anchor separately from the model.
        const ctx = chart.ctx;
        const fill = ctx.fillText;
        ctx.fillText = function (text, x, y, ...args) {
            if (typeof text === "string" && text.startsWith("✈ ") && auditLabels.length < 256)
                auditLabels.push([text, x, y, this.measureText(text).width]);
            return fill.call(this, text, x, y, ...args);
        };
    } else if (step === "Show tooltip") {
        if (auditMove) {
            const rect = ROOT.getBoundingClientRect();
            snapshot.event = [auditMove.clientX - rect.left, auditMove.clientY - rect.top];
            snapshot.offset = [auditMove.offsetX, auditMove.offsetY];
        }
        snapshot.box = [model.x, model.y, model.width, model.height];
        snapshot.caret = [model.caretX, model.caretY];
        snapshot.label = auditLabels.find(line => line[0] === target) || null;
        snapshot.lines = auditLabels.length;
    }
    return snapshot;
};
