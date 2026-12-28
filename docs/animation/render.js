// SPDX-License-Identifier: GPL-3.0-only
// Renders the README animation. Usage: node render.js [first frame] [frame after the last]

import {execFileSync} from 'node:child_process';
import {mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {createServer} from 'node:http';
import {tmpdir} from 'node:os';
import {extname, join, normalize} from 'node:path';
import {fileURLToPath} from 'node:url';

import {chromium} from 'playwright';

const FPS = 25;
const WORKERS = 4;
const WIDTH = 1920; // rendered larger than needed, then scaled down
const ROOT = fileURLToPath(new URL('.', import.meta.url));

// Shutter samples per frame: more where things move faster.
const FAST = [[4.25, 4.95], [10.35, 10.95]];
const MOVING = [[0.95, 1.9], [4, 6.05], [6.1, 7], [7.6, 8.35], [10.25, 11.5]];
const inside = (time, ranges) => ranges.some(([from, to]) => time > from && time < to);
const samples = time => (inside(time, FAST) ? 9 : inside(time, MOVING) ? 6 : 1);

const TYPES = {'.html': 'text/html', '.js': 'text/javascript'};
const server = createServer((request, response) => {
    const path = normalize(new URL(request.url, 'http://localhost').pathname);
    try {
        const body = readFileSync(join(ROOT, path));
        response.writeHead(200, {'Content-Type': TYPES[extname(path)] ?? 'application/octet-stream'});
        response.end(body);
    } catch {
        response.writeHead(404).end();
    }
});
await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));

const frames = mkdtempSync(join(tmpdir(), 'screenlob-animation-'));
const browsers = [];
try {
    const open = async () => {
        // One browser each: pages of one browser would share a single drawing process.
        const browser = await chromium.launch({
            args: ['--use-gl=angle', '--use-angle=swiftshader', '--enable-unsafe-swiftshader', '--ignore-gpu-blocklist'],
        });
        browsers.push(browser);
        const page = await browser.newPage({viewport: {width: WIDTH, height: WIDTH * 9 / 16}});
        await page.goto(`http://127.0.0.1:${server.address().port}/index.html?w=${WIDTH}`);
        await page.waitForFunction('window.ready');
        return page;
    };
    const pages = await Promise.all(Array.from({length: WORKERS}, open));
    const total = Math.round(await pages[0].evaluate('DUR') * FPS);
    const first = Number(process.argv[2] ?? 0);
    const end = Math.min(Number(process.argv[3] ?? total), total);

    let next = first;
    await Promise.all(pages.map(async page => {
        while (next < end) {
            const frame = next++;
            const time = frame / FPS;
            const image = await page.evaluate(([t, n]) => shoot(t, n), [time, samples(time)]);
            const name = String(frame - first).padStart(4, '0');
            writeFileSync(join(frames, `${name}.jpg`), Buffer.from(image.split(',')[1], 'base64'));
        }
    }));

    const input = ['-y', '-loglevel', 'error', '-framerate', String(FPS), '-i', join(frames, '%04d.jpg')];
    // Not libwebp_anim: it leaves out small changes, which shows as blocks in the dark areas.
    execFileSync('ffmpeg', [...input, '-vf', 'scale=1440:-1:flags=lanczos',
        '-c:v', 'libwebp', '-quality', '78', '-loop', '0', 'screenlob.webp'], {stdio: 'inherit'});
    execFileSync('ffmpeg', [...input, '-vf', 'format=yuv420p',
        '-c:v', 'libx264', '-crf', '17', '-movflags', '+faststart', 'screenlob.mp4'], {stdio: 'inherit'});
} finally {
    await Promise.all(browsers.map(browser => browser.close()));
    server.close();
    rmSync(frames, {recursive: true});
}
