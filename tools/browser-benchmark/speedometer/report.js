(function report() {
    const poll = setInterval(() => {
        const score = document.getElementById('result-number')?.textContent.trim();
        if (!/^\d/.test(score || '')) return;
        clearInterval(poll);
        const rows = benchmarkClient._measuredValuesList.map(v => ({
            score: v.score, suites: Object.fromEntries(Object.entries(v.tests).map(([k,t]) => [k,t.total]))
        }));
        document.title = 'RESULT ' + JSON.stringify(globalThis.observations || rows);
    }, 250);
})();
