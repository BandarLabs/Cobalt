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
    const rounds = mode === 'timing' ? 3 : 1;
    const browser = await chromium.launch({channel:'chrome', headless:true, chromiumSandbox:true});
    try {
        const ctx = await browser.newContext({viewport:{width:1280,height:900},deviceScaleFactor:2,serviceWorkers:'block'});
        const page = await ctx.newPage();
        const absent = new Set();
        const home = 'https://browserbench.org/Speedometer3.1/';
        await ctx.route('**/*', async route => {
            const key = route.request().url().split(/[?#]/)[0];
            const res = files.get(key);
            if (res) {
                if (key === home)
                    return route.fulfill({...res,body:res.body.toString().replace('</body>', '<script>'+(mode === 'audit' ? read('audit.js') : '')+read('report.js')+'</script></body>')});
                return route.fulfill(res);
            }
            absent.add(key);
            return route.abort();
        });
        const date = new Date();
        await page.goto(home+'?iterationCount='+rounds+'&startAutomatically=true');
        await page.waitForFunction(() => document.title.startsWith('RESULT '),null,{timeout:90000});
        const result = JSON.parse((await page.title()).slice(7));
        const row = {date,engine:browser.version(),manifest:hash(manifest),mode,rounds,absent:[...absent],result};
        if (mode === 'timing') row.score=result.reduce((s,r) => s+r.score,0)/rounds;
        console.log(JSON.stringify(row));
        if (mode === 'timing') {
            assert.equal(result.length,rounds);
            for (const r of result) {
                assert.equal(Object.keys(r.suites).length,20);
                assert(r.score > 0 && Object.values(r.suites).every(t => t>0));
            }
        } else {
            assert.equal(Object.keys(result).length,12);
            for (const [name,steps] of Object.entries(result))
                assert.deepEqual(steps,[['Adding100Items',100,0],['CompletingAllItems',100,100],['DeletingAllItems',0,0]],name);
        }
        assert.equal(absent.size,0,'Missing requests');
    } finally { await browser.close(); }
})().catch(err=>{ console.error(err); process.exitCode=1; });
