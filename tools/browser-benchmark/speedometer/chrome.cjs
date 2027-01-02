const audit = require("./validate.cjs");
// Same 169 response bodies and dimensions in headless stable Chrome.
const { chromium } = require('playwright');
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');
const assert = require('node:assert/strict');
const read = p => fs.readFileSync(path.join(__dirname, p));
const hash = b => crypto.createHash('sha256').update(b).digest('hex');
const manifest = read('manifest.json');
const files = new Map();
for (const [url,[sha,contentType]] of Object.entries(JSON.parse(manifest))) {
    const body = read('assets/'+encodeURIComponent(url.slice(8)));
    assert.equal(hash(body),sha);
    files.set(url, {body,contentType});
}
(async () => {
    const mode = process.argv[2] || 'timing';
    assert(['timing', 'audit', 'tooltip'].includes(mode));
    const untimed = mode !== 'timing';
    const rounds = mode === 'timing' ? 3 : 1;
    const executable = process.env.CHROME_BIN
        ? {executablePath:process.env.CHROME_BIN}
        : {channel:'chrome'};
    const flags = process.env.CHROME === 'ignition' ? '--no-sparkplug --no-maglev --no-turbofan' : '';
    const args = flags ? ['--js-flags=' + flags] : [];
    const browser = await chromium.launch({...executable, headless:true, chromiumSandbox:true, args});
    try {
        const ctx = await browser.newContext({viewport:{width:1280,height:900},deviceScaleFactor:2,serviceWorkers:'block'});
        const page = await ctx.newPage();
        const absent = new Set(), errors = [];
        page.on('pageerror', error => errors.push(error.message));
        const home = 'https://browserbench.org/Speedometer3.1/';
        await ctx.route('**/*', async route => {
            const key = route.request().url().split(/[?#]/)[0];
            const res = files.get(key);
            if (res) {
                if (key === home)
                    return route.fulfill({...res,body:res.body.toString().replace('</body>', '<script>'+(untimed ? read('audit.js') : '')+read('report.js')+'</script></body>')});
                if (untimed && key.endsWith('/charts/dist/assets/chartjs-7fd89fd7.js'))
                    return route.fulfill({...res, body: res.body.toString() + '\n' + read('chart-probe.js')});
                return route.fulfill(res);
            }
            absent.add(key);
            return route.abort();
        });
        const date = new Date();
        await page.goto(home+'?iterationCount='+rounds+'&startAutomatically=true'+(mode === 'tooltip' ? '&suite=Charts-chartjs' : ''));
        // Speedometer can restore its title before a second Playwright call reads it.
        const captured = await page.waitForFunction(() => {
            const title = document.title;
            return title.startsWith('RESULT ') && title;
        }, null, {timeout:90000});
        const result = JSON.parse((await captured.jsonValue()).slice(7));
        const row = {date,platform:process.platform,engine:browser.version(),manifest:hash(manifest),mode,rounds,absent:[...absent],errors,result};
        if (flags) row.flags = flags;
        if (mode === 'timing') row.score=result.reduce((s,r) => s+r.score,0)/rounds;
        if (untimed) row.tooltip = audit.tooltipReport(result, row.manifest);
        console.log(JSON.stringify(row));
        if (mode === 'timing') {
            assert.equal(result.length,rounds);
            for (const r of result) {
                assert.equal(Object.keys(r.suites).length,20);
                assert(r.score > 0 && Object.values(r.suites).every(t => t>0));
            }
        } else {
            if (mode === 'tooltip') assert.equal(row.tooltip.status, 'PASS', row.tooltip.reason);
            else audit(result);
        }
        assert.equal(absent.size,0,'Missing requests');
        assert.deepEqual(errors, [], 'Uncaught errors');
    } finally { await browser.close(); }
})().catch(err=>{ console.error(err); process.exitCode=1; });
