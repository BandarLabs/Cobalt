import { messages } from './messages.mjs';
import audit from "./validate.cjs";
// macOS and Linux page + GPU driver. No GUI, external requests or browser profile.
import { spawn, execFileSync } from 'node:child_process';
import { readFileSync, existsSync } from 'node:fs';
import { createHash } from 'node:crypto';
import { join, resolve, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import { setTimeout as sleep } from 'node:timers/promises';
import assert from 'node:assert/strict';

const dir = dirname(fileURLToPath(import.meta.url));
const [binary, mode = 'timing', count = '3'] = process.argv.slice(2);
assert(binary && existsSync(binary), 'node run.mjs ENGINE [timing|audit|tooltip|style|invalidation|reader] [iterations]');
assert(['timing', 'audit', 'tooltip', 'style', 'invalidation', 'reader'].includes(mode));
const rounds = mode === 'timing' ? Number(count) : 1;
assert(Number.isInteger(rounds) && rounds > 0);
const read = file => readFileSync(join(dir, file), 'utf8');
const hash = data => createHash('sha256').update(data).digest('hex');
const manifest = read('manifest.json');
const meta = { date: new Date(), platform: process.platform, mode, rounds, engine: hash(readFileSync(binary)), manifest: hash(manifest) };
meta.driver = hash(['run.mjs', 'messages.mjs', 'report.js'].map(read).join('\0'));
meta.pipe = { bytes: 0, messages: 0, decodedBytes: 0 };
const untimed = mode === 'audit' || mode === 'tooltip';
const files = new Map();
for (const [url, [sha, mime]] of Object.entries(JSON.parse(manifest))) {
    const data = readFileSync(join(dir, 'assets', encodeURIComponent(url.slice(8))));
    assert.equal(hash(data), sha, url);
    const body = untimed && url.endsWith('/charts/dist/assets/chartjs-7fd89fd7.js')
        ? Buffer.from(data.toString() + '\n' + read('chart-probe.js')) : data;
    files.set(url, [body, mime]);
}

const home = 'https://browserbench.org/Speedometer3.1/';
const local = ['style', 'invalidation', 'reader'].includes(mode);
const url = local ? 'https://example.test/' :
    home + '?iterationCount=' + rounds + '&startAutomatically=true' + (mode === 'tooltip' ? '&suite=Charts-chartjs' : '');
const hook = '<script>' + (untimed ? read('audit.js') : '') + read('report.js') + '</script>';
const html = local ? read(mode+'.html') : files.get(home)[0].toString().replace('</body>',hook+'</body>');
const page = spawn(resolve(binary), ['page','3'], {stdio:['pipe','pipe','ignore','pipe'], env:{}});
const gpu = spawn(resolve(binary), ['gpu'], {stdio:[page.stdio[3],page.stdio[3],'ignore']});
let failure, result, lastStats;
for (const stream of [page, gpu, page.stdin, page.stdio[3]]) stream.on('error', e => failure = e);
function send(kind,...fields) {
    const args = fields.map(v => Buffer.isBuffer(v) ? v : Buffer.from(String(v)));
    const b = Buffer.alloc(9 + args.reduce((n,v) => n + 4 + v.length, 0));
    b.writeUInt32BE(b.length-4);
    b[4] = kind.charCodeAt(0);
    let at = 9;
    for (const arg of args) {
        b.writeUInt32BE(arg.length,at);
        arg.copy(b,at+4);
        at += 4 + arg.length;
    }
    page.stdin.write(b);
}
function receive(msg) {
    const kind = String.fromCharCode(msg[4]);
    if (kind === 'Q') return send('l',0);
    if (kind !== 'S' && kind !== 'R') return;
    const args = [];
    for (let i=9; i<msg.length;) {
        const n = msg.readUInt32BE(i);
        if (n > msg.length - i - 4) throw Error('Invalid engine field');
        args.push(msg.toString('utf8',i+4,i+4+n));
        i += n+4;
    }
    if (kind === 'R') {
        const [id,,request] = args;
        // The synthetic page has no icon. Its optional browser request can
        // race the final title update. Never relax the Speedometer manifest.
        if (local && request === 'https://example.test/favicon.ico')
            return send('H', id, 204, request, Buffer.alloc(0));
        const data = files.get(request.split(/[?#]/)[0]);
        if (!data) throw Error('Resource outside manifest ' + request);
        send('H', id, 200, request, data[0], 'content-type', data[1]);
    } else {
        // The existing status poll already includes page-thread counters.
        // No extra messages or script instrumentation in scored iterations.
        const stats = lastStats = {};
        for (let i=1; i<args.length; i+=2) {
            const key = args[i], value = args[i+1];
            if (key === 'title' && value.startsWith('RESULT '))
                result = JSON.parse(value.slice(7));
            if (['frames','processor','scripts','layout','paint','longest','heap','peak','open'].includes(key))
                stats[key] = Number(value);
            if (['failed','cuts','console'].includes(key) && value)
                stats[key] = value.slice(0, 2000);
        }
    }
}
const drain = messages(receive, meta.pipe);
page.stdout.on('data', chunk => {
    if (failure) return;
    try { drain(chunk); } catch (e) { failure = e; }
});
try {
    const start = Date.now();
    const viewport = mode === 'reader' ? [758,1024,1] : [1280,900,2];
    send('I',...viewport,url,200,html,'','content-type','text/html; charset=utf-8');
    send('h',1);
    while (!result) {
        if (failure) throw failure;
        if ([page,gpu].some(c => c.exitCode !== null || c.signalCode)) throw Error('Engine stopped');
        if (Date.now() - start > 60000 + rounds*30000) throw Error('Timeout');
        await sleep(100);
        send('q',1);
    }
    meta.elapsedMs = Date.now() - start;
    meta.stats = lastStats;
    assert(!lastStats.failed, 'Resource failures: ' + lastStats.failed);
    assert(!lastStats.cuts, 'Engine stopped work: ' + lastStats.cuts);
    if (untimed) meta.tooltip = audit.tooltipReport(result, meta.manifest);
    if (mode === 'timing') {
        assert.equal(result.length,rounds);
        for (const row of result) {
            assert.equal(Object.keys(row.suites).length,20);
            assert(Object.values(row.suites).every(x => x > 0 && Number.isFinite(x)));
            assert(row.score > 0 && Number.isFinite(row.score));
        }
        meta.score = result.reduce((s,r) => s+r.score,0)/rounds;
    } else if (mode === 'tooltip') {
        assert.equal(meta.tooltip.status, 'PASS', meta.tooltip.reason);
    } else if (mode === 'audit') {
        audit(result);
    } else {
        assert.equal(result.errors,0);
        assert(result.ms > 0);
    }
    const ins = Number(execFileSync('python3', ['-I',join(dir,'instructions.py'),String(page.pid)]));
    if (ins > 0) meta.millionInstructionsPerRound = ins / rounds / 1e6;
    console.log(JSON.stringify({...meta,result}));
} catch(e) {
    console.log(JSON.stringify({...meta,stats:lastStats,error:String(e),result}));
    process.exitCode = 1;
} finally {
    page.kill('SIGKILL');
    gpu.kill('SIGKILL');
}
