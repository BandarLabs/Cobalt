const assert = require('node:assert/strict');

// Expectations for the pinned default suite. Check the named steps in order
// so one successful interaction cannot stand in for a missing one.
const todos = [
    'JavaScript-ES5', 'JavaScript-ES6-Webpack-Complex-DOM', 'WebComponents',
    'React-Complex-DOM', 'React-Redux', 'Backbone', 'Angular-Complex-DOM',
    'Vue', 'jQuery', 'Preact-Complex-DOM', 'Svelte-Complex-DOM', 'Lit-Complex-DOM'
];

function audit(data) {
    assert.equal(Object.keys(data).length, 20);
    for (const name of todos) {
        assert.deepEqual(data['TodoMVC-' + name], [
            ['Adding100Items', 100, 0], ['CompletingAllItems', 100, 100], ['DeletingAllItems', 0, 0]
        ], name);
    }
    function steps(name, expected) {
        const rows = data[name];
        assert.deepEqual(rows?.map(row => row[0]), expected, name);
        return rows.map(row => row.slice(1));
    }
    for (const name of ['NewsSite-Next', 'NewsSite-Nuxt']) {
        const news = steps(name, ['NavigateToUS', 'NavigateToWorld', 'NavigateToPolitics']);
        assert.deepEqual(news.map(([route, title, articles]) => [route, title, articles]), [
            ['#/us', 'World NewsHappening Toda', 30], ['#/world', 'Global trendsAfricaPhoto', 30], ['#/politics', 'What Really MattersFire ', 28]
        ], name);
    }
    for (const name of ['Editor-CodeMirror', 'Editor-TipTap']) {
        const [[length, before], [after, highlights]] = steps(name, ['Long', 'Highlight']);
        // CodeMirror virtualizes lines. Its rendered text can vary with font metrics.
        assert(length >= (name === 'Editor-TipTap' ? 200000 : 1000) && length === after, name);
        assert(Number.isInteger(before) && highlights > before, name + ' highlighting');
    }
    assert.deepEqual(steps('Charts-observable-plot', ['Stacked by 6', 'Stacked by 20', 'Dotted']),
        [[340, 0], [986, 0], [0, 607]], 'plot marks');
    const stock = steps('React-Stockcharts-SVG', ['Render', 'PanTheChart', 'ZoomTheChart']);
    assert(stock.every(([rects, paths]) => rects > 0 && paths > 0), 'empty stock chart');
    assert.notDeepEqual(stock[0], stock[1], 'stock pan');
    assert(stock[2][0] < stock[1][0], 'stock zoom');
    canvas(data, 'Charts-chartjs', chartSteps);
    canvas(data, 'Perf-Dashboard', ['Render', 'SelectingPoints', 'SelectingRange']);
}

const chartSteps = ['Draw scatter', 'Show tooltip', 'Draw opaque scatter'];
function canvas(data, name, actions) {
    const rows = data[name];
    assert.deepEqual(rows?.map(row => row[0]), actions, name);
    for (const [, width, height, filled, sum] of rows) {
        assert([width, height, filled, sum].every(n => Number.isSafeInteger(n) && n > 0), name);
        assert.equal(width, rows[0][1], name);
        assert.equal(height, rows[0][2], name);
        assert(filled < Math.ceil(width * height / 17), name + ' solid canvas');
    }
    assert.equal(new Set(rows.map(row => row[4])).size, 3, name + ' unchanged canvas');
    assert(rows[1][3] > rows[0][3], name + ' missing overlay');
    return rows;
}

// Compare with the pinned Chrome observation in CSS pixels. In particular,
// the expected tooltip extends below the canvas; only its visible part can
// have pixels. A random nearby point can produce a convincing overlay too.
const reference = require('./chart-reference.json');
function near(actual, expected, tolerance, what) {
    assert(Array.isArray(actual) && actual.length === expected.length &&
        expected.every((v,i) => Number.isFinite(actual[i]) && Math.abs(v - actual[i]) <= tolerance),
        what + ': expected ' + expected + ', got ' + actual);
}
function tooltip(data) {
    const frames = canvas(data, 'Charts-chartjs', chartSteps);
    const expected = reference.result['Charts-chartjs'];
    for (const [i, [, width, height, , , state]] of frames.entries()) {
        const control = expected[i][5];
        assert(state, 'missing Chart.js observations');
        assert.deepEqual([width,height], expected[i].slice(1,3), 'canvas backing size');
        assert.deepEqual(state.chart, control.chart, 'chart size and scale');
        near(state.area, control.area, 2, 'plot bounds');
        near(state.point, control.point, 1, 'hover point');
        assert.equal(state.opaque, control.opaque, 'opaque toggle');
        assert.equal(state.opacity, control.opacity, 'tooltip visibility');
        if (i !== 1) {
            assert.deepEqual(state.active, [], 'tooltip still active');
            assert.equal(state.target, null, 'tooltip still present');
        }
    }
    const state = frames[1][5], control = expected[1][5];
    near(state.event, state.point, 1, 'mouse event outside point');
    near(state.offset, control.offset, 0, 'mouse offset');
    assert.deepEqual(state.active, control.active, 'hovered flights');
    assert.equal(state.target, control.target, 'selected route');
    assert.equal(state.lines, control.active.length, 'painted route count');
    assert.equal(state.label?.[0], control.target, 'painted route');
    near(state.caret, control.caret, 1, 'tooltip caret');
    near(state.box, control.box, 4, 'tooltip bounds');
    near(state.label.slice(1), control.label.slice(1), 4, 'route text bounds');

    const [w,h,scale] = state.chart, [x,y,width,height] = state.box;
    const visible = (Math.min(w, x+width) - Math.max(0,x)) * (Math.min(h, y+height) - Math.max(0,y));
    const {inside,dark,white,text} = state.samples;
    assert([inside,dark,white,text].every(n => Number.isSafeInteger(n) && n > 0), 'missing tooltip pixels');
    assert(Math.abs(inside - visible * scale * scale / 17) <= inside * .02, 'clipped sample area');
    assert(dark > inside * .5 && white > inside * .02 && dark + white <= inside, 'tooltip contrast');
    assert(text >= 20 && text <= white, 'route text pixels');
}

audit.tooltip = tooltip;
audit.tooltipReport = (data, manifest) => {
    try {
        assert.equal(manifest, reference.manifest, 'Chart.js reference uses a different manifest');
        tooltip(data);
        return {status:'PASS', chrome:reference.engine};
    } catch (error) {
        return {status:'FAIL', chrome:reference.engine, reason:error.message};
    }
};
module.exports = audit;
