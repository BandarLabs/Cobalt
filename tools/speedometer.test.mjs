import assert from 'node:assert/strict';
import test from 'node:test';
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
