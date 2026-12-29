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
    for (const [name, actions] of [
        ['Charts-chartjs', ['Draw scatter', 'Show tooltip', 'Draw opaque scatter']],
        ['Perf-Dashboard', ['Render', 'SelectingPoints', 'SelectingRange']]
    ]) {
        const frames = steps(name, actions);
        for (const [width, height, filled, sum] of frames) {
            assert([width, height, filled, sum].every(n => Number.isSafeInteger(n) && n > 0), name);
            assert.equal(width, frames[0][0], name);
            assert.equal(height, frames[0][1], name);
            assert(filled < Math.ceil(width * height / 17), name + ' solid canvas');
        }
        assert.equal(new Set(frames.map(row => row[3])).size, 3, name + ' unchanged canvas');
        assert(frames[1][2] > frames[0][2], name + ' missing overlay');
    }
}
module.exports = audit;
