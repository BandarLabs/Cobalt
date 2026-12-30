import assert from 'node:assert/strict';
import test from 'node:test';
import { readFileSync } from 'node:fs';
import { createHash } from 'node:crypto';
import { messages } from './browser-benchmark/speedometer/messages.mjs';
import audit from './browser-benchmark/speedometer/validate.cjs';

// A valid run with synthetic pixel counts. No browser or downloads needed.
function example() {
    const data = {};
    for (const variant of [
        'JavaScript-ES5', 'JavaScript-ES6-Webpack-Complex-DOM', 'WebComponents',
        'React-Complex-DOM', 'React-Redux', 'Backbone', 'Angular-Complex-DOM',
        'Vue', 'jQuery', 'Preact-Complex-DOM', 'Svelte-Complex-DOM', 'Lit-Complex-DOM'
    ]) {
        data['TodoMVC-' + variant] = [
            ['Adding100Items', 100, 0], ['CompletingAllItems', 100, 100], ['DeletingAllItems', 0, 0]
        ];
    }
    for (const variant of ['Next', 'Nuxt']) {
        data['NewsSite-' + variant] = [
            ['NavigateToUS', '#/us', 'World NewsHappening Toda', 30],
            ['NavigateToWorld', '#/world', 'Global trendsAfricaPhoto', 30],
            ['NavigateToPolitics', '#/politics', 'What Really MattersFire ', 28]
        ];
    }
    data['Editor-CodeMirror'] = [['Long', 2000, 0], ['Highlight', 2000, 43]];
    data['Editor-TipTap'] = [['Long', 230000, 4], ['Highlight', 230000, 256]];
    data['Charts-observable-plot'] = [['Stacked by 6', 340, 0], ['Stacked by 20', 986, 0], ['Dotted', 0, 607]];
    data['React-Stockcharts-SVG'] = [['Render', 40, 20], ['PanTheChart', 41, 21], ['ZoomTheChart', 10, 5]];
    data['Charts-chartjs'] = [['Draw scatter', 200, 100, 8, 100], ['Show tooltip', 200, 100, 20, 200], ['Draw opaque scatter', 200, 100, 8, 120]];
    data['Perf-Dashboard'] = [['Render', 200, 100, 2, 100], ['SelectingPoints', 200, 100, 5, 200], ['SelectingRange', 200, 100, 9, 300]];
    return data;
}

test('audit requires all 58 named steps', () => {
    const data = example();
    audit(data);
    assert.equal(Object.values(data).flat().length, 58);
    for (const steps of Object.values(data)) {
        const step = steps.pop();
        assert.throws(() => audit(data));
        steps.push(step);
    }
});

test('a complete timing run can still produce incorrect content', () => {
    for (const breakOne of [
        d => { d['TodoMVC-React-Redux'][1][2] = 99; },
        d => { d['NewsSite-Nuxt'][1][2] = d['NewsSite-Nuxt'][0][2]; },
        d => { d['NewsSite-Next'][2][1] = '#/us'; },
        d => { d['Editor-CodeMirror'][1][2] = 0; },
        d => { d['Editor-TipTap'][1][1] = 0; },
        d => { d['Charts-observable-plot'][2][2] = 0; },
        d => { d['React-Stockcharts-SVG'][1] = ['PanTheChart', 40, 20]; },
        d => { d['Charts-chartjs'][1][3] = 0; },
        d => { d['Perf-Dashboard'][2][4] = 200; }
    ]) {
        const data = example();
        breakOne(data);
        assert.throws(() => audit(data));
    }
});

const kit = new URL('./browser-benchmark/speedometer/', import.meta.url);
const control = JSON.parse(readFileSync(new URL('chart-reference.json', kit)));

test('the tooltip reference uses this manifest and has no missing or failed requests', () => {
    const manifest = readFileSync(new URL('manifest.json', kit));
    assert.equal(control.manifest, createHash('sha256').update(manifest).digest('hex'));
    assert.equal(control.mode, 'tooltip');
    assert.equal(control.rounds, 1);
    assert.deepEqual(control.absent, []);
    assert.deepEqual(control.errors, []);
    audit.tooltip(control.result);
});

test('strict tooltip compares the pinned workload and tolerates small raster differences', () => {
    const data = structuredClone(control.result);
    const hover = data['Charts-chartjs'][1][5];
    hover.box[2] -= 2;
    hover.samples.inside -= 180;
    hover.samples.text -= 40;
    assert.equal(audit.tooltipReport(data, control.manifest).status, 'PASS');
    assert.equal(audit.tooltipReport(data, 'different assets').status, 'FAIL');
});

test('a changed scatter canvas alone cannot establish tooltip correctness', () => {
    for (const change of [
        (s, rows) => { rows[0][5].opacity = 1; },
        (s, rows) => { rows[2][5].opaque = false; },
        (s, rows) => { rows[2][5].active.push(2426); },
        s => { s.event[1] += 50; },
        s => { s.offset = [142,141]; },
        s => { s.active = [34,1973,3696]; },
        s => { s.active[3]++; },
        s => { s.target = 'wrong route'; },
        s => { s.label[0] = 'wrong route'; },
        s => { s.label[2] = 400; },
        s => { s.lines = 0; },
        s => { s.chart[2] = 1; },
        s => { s.caret[1] += 20; },
        s => { s.box[2] -= 75; },
        s => { s.samples.inside *= 2; },
        s => { s.samples.dark = 1; },
        s => { s.samples.text = 0; }
    ]) {
        const data = example();
        const rows = data['Charts-chartjs'] = structuredClone(control.result['Charts-chartjs']);
        change(rows[1][5], rows);
        audit(data); // Keep A/B timings available even when the baseline has this defect.
        assert.equal(audit.tooltipReport(data, control.manifest).status, 'FAIL', String(change));
    }
});

test('image data is drained across chunk boundaries before the next control message', () => {
    const record = (kind, n) => {
        const frame = Buffer.alloc(n, 0x53);
        frame.writeUInt32BE(n - 4);
        frame[4] = kind.charCodeAt(0);
        return frame;
    };
    const first = record('S', 31), request = record('R', 128), question = record('Q', 9);
    const tile = record('i', 65537), image = record('F', 137);
    const all = Buffer.concat([first, tile, request, image, question]);
    for (const size of [1, 3, 5, 11, 256, all.length]) {
        const counts = {bytes: 0, messages: 0, decodedBytes: 0};
        const seen = [];
        const feed = messages(msg => seen.push(msg), counts);
        for (let at = 0; at < all.length; at += size) feed(all.subarray(at, at + size));
        assert.deepEqual(seen, [first, request, question]);
        assert.deepEqual(counts, {bytes: all.length, messages: 5, decodedBytes: 168});
    }
});

test('oversized and short image frames fail even when split across reads', () => {
    for (const size of [0, 4, 128 * 1024 * 1024]) {
        const feed = messages(() => assert.fail(), {bytes: 0});
        const data = Buffer.alloc(5);
        data.writeUInt32BE(size);
        data[4] = 'F'.charCodeAt(0);
        feed(data.subarray(0, 2));
        assert.throws(() => feed(data.subarray(2)), /Invalid engine frame/);
    }
});
