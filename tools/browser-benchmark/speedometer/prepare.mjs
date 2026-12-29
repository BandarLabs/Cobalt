// Build the cache once, outside measured runs. Keep the response bytes
// local and stop on any mismatch with the published manifest.
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { createHash } from 'node:crypto';
import { fileURLToPath } from 'node:url';
import { join, dirname } from 'node:path';
import assert from 'node:assert/strict';

const dir = dirname(fileURLToPath(import.meta.url));
const files = Object.entries(JSON.parse(await readFile(join(dir, 'manifest.json'), 'utf8')));
await mkdir(join(dir, 'assets'), { recursive: true });
for (const [url, [sha]] of files) {
    assert(url.startsWith('https://browserbench.org/Speedometer3.1/'));
    const file = join(dir, 'assets', encodeURIComponent(url.slice(8)));
    let body;
    try {
        body = await readFile(file);
    } catch (e) {
        if (e.code !== 'ENOENT') throw e;
    }
    const cached = Boolean(body);
    if (!cached) {
        const response = await fetch(url, { redirect: 'error', signal: AbortSignal.timeout(30000) });
        if (!response.ok) throw new Error(url + ' HTTP ' + response.status);
        body = Buffer.from(await response.arrayBuffer());
    }
    assert.equal(createHash('sha256').update(body).digest('hex'), sha, url);
    if (!cached) await writeFile(file, body, { flag: 'wx' });
}
console.log('Verified', files.length, 'resources');
