// SPDX-License-Identifier: GPL-3.0-only
// 2D content of both screens. Shared desktop coordinates: TV x 210..1710, y -844..0; laptop x 240..1680, y 0..900.
export const TV = {x: 210, y: -843.75, w: 1500, h: 843.75},
    LP = {x: 240, y: 0, w: 1440, h: 900};
export const cl = (v, a = 0, b = 1) => Math.min(b, Math.max(a, v));
export const seg = (t, a, b) => cl((t - a) / (b - a));
export const io = x => (x < 0.5 ? 4 * x ** 3 : 1 - (-2 * x + 2) ** 3 / 2),
    out = x => 1 - (1 - x) ** 3;
export const back = x => 1 + 2.2 * (x - 1) ** 3 + 1.2 * (x - 1) ** 2;
const mix = (a, b, k) => a + (b - a) * k;
export const REPO = 'dziurka/screenlob';
const F = (w, s) => `${w} ${s}px Inter`;
export const TL = {
    menu: 0.25,
    click1: 0.95,
    hover2: 2.05,
    hover3: 2.75,
    back: 3.4,
    click2: 4.1,
    launch: 4.3,
    hit: 5.3,
    grabA: 6,
    dropA: 7.1,
    grabB: 7.5,
    dropB: 8.4,
    stop: 10.3,
    end: 11.55,
};
function rr(c, x, y, w, h, r, f) {
    c.beginPath();
    c.roundRect(x, y, w, h, r);
    c.fillStyle = f;
    c.fill();
}
function wall(c, s, P) {
    const g = c.createLinearGradient(s.x, s.y, s.x + s.w, s.y + s.h);
    const p = s === TV ? P.tv : P.lp;
    g.addColorStop(0, p[0]);
    g.addColorStop(1, p[1]);
    c.fillStyle = g;
    c.fillRect(s.x, s.y, s.w, s.h);
    // concentric lob arcs
    c.lineWidth = s.h * 0.085;
    for (let i = 0; i < 4; i++) {
        c.strokeStyle = p[2];
        c.globalAlpha = 0.16 + 0.09 * i;
        c.beginPath();
        c.arc(s.x + s.w * 0.62, s.y + s.h * 1.02, s.h * (0.92 - 0.2 * i), Math.PI, 2 * Math.PI);
        c.stroke();
    }
    c.globalAlpha = 1;
}
function frame(c, w, dark, title) {
    c.save();
    c.shadowColor = 'rgba(0,0,0,.45)';
    c.shadowBlur = 50;
    c.shadowOffsetY = 20;
    rr(c, 0, 0, w.w, w.h, 18, dark ? '#1e1e24' : '#fff');
    c.restore();
    c.save();
    c.beginPath();
    c.roundRect(0, 0, w.w, w.h, 18);
    c.clip();
    c.fillStyle = dark ? '#2e2e36' : '#ebebee';
    c.fillRect(0, 0, w.w, 54);
    c.restore();
    c.fillStyle = dark ? '#fff' : '#2b2a31';
    c.font = F(700, 22);
    c.textAlign = 'center';
    c.fillText(title, w.w / 2, 35);
    c.textAlign = 'left';
    rr(c, w.w - 42, 13, 28, 28, 14, dark ? '#45454f' : '#d6d6db');
    c.strokeStyle = dark ? '#fff' : '#333';
    c.lineWidth = 2.5;
    c.beginPath();
    c.moveTo(w.w - 33, 22);
    c.lineTo(w.w - 23, 32);
    c.moveTo(w.w - 23, 22);
    c.lineTo(w.w - 33, 32);
    c.stroke();
}
const code = [
    [
        0,
        [
            ['fn ', '#ff7ab2'],
            ['lob', '#6bdfff'],
            ['(window: Window) {', '#eee'],
        ],
    ],
    [
        1,
        [
            ['let ', '#ff7ab2'],
            ['tv = ', '#eee'],
            ['find_tv', '#6bdfff'],
            ['();', '#eee'],
        ],
    ],
    [
        1,
        [
            ['let ', '#ff7ab2'],
            ['arc = ', '#eee'],
            ['"high and gentle"', '#ffb454'],
            [';', '#eee'],
        ],
    ],
    [0, []],
    [1, [['// your windows, but bigger', '#8c8c9a']]],
    [
        1,
        [
            ['tv.', '#eee'],
            ['catch', '#6bdfff'],
            ['(window, arc);', '#eee'],
        ],
    ],
    [0, [['}', '#eee']]],
];
function editor(c, w, t) {
    frame(c, w, true, REPO + ' · main.rs');
    let n = Math.floor(seg(t, TL.dropB, TL.stop - 0.3) * 60),
        y = 104;
    code.forEach(([ind, parts], i) => {
        c.font = '500 27px "DejaVu Sans Mono"';
        c.fillStyle = '#62626e';
        c.fillText(i + 1, 24, y);
        let x = 70 + ind * 44;
        for (const [s, col] of parts) {
            c.fillStyle = col;
            c.fillText(s, x, y);
            x += c.measureText(s).width;
        }
        y += 47;
    });
    const s = 'lob(everything);'.slice(0, Math.floor((n / 3) * (1 - seg(t, TL.stop, TL.stop + 0.7))));
    c.fillStyle = '#62626e';
    c.fillText(8, 24, y);
    c.fillText(9, 24, y + 47);
    c.fillStyle = '#6bdfff';
    c.fillText(s, 70, y + 47);
    const cx = 70 + c.measureText(s).width;
    if ((n && n < 60) || t % 1 < 0.5) {
        c.fillStyle = '#fff';
        c.fillRect(cx + 3, y + 22, 3, 32);
    }
}
function chart(c, w, t) {
    frame(c, w, false, 'Dashboard');
    c.fillStyle = '#1c1b22';
    c.font = F(700, 30);
    c.fillText('Deploys this week', 36, 104);
    const v = [0.35, 0.55, 0.42, 0.7, 0.62, 0.9, 0.78],
        bw = (w.w - 72) / 7;
    v.forEach((h, i) => {
        const k = 0.93 + 0.07 * Math.sin((t * 2 * Math.PI * 2) / TL.end + i),
            H = (w.h - 200) * h * k;
        rr(c, 36 + i * bw, w.h - 60 - H, bw - 16, H, 9, i == 5 ? '#ff6a3d' : '#3f7be0');
        c.fillStyle = '#6a6872';
        c.font = F(600, 20);
        c.textAlign = 'center';
        c.fillText('MTWTFSS'[i], 36 + i * bw + (bw - 16) / 2, w.h - 26);
        c.textAlign = 'left';
    });
}
function chat(c, w) {
    frame(c, w, false, 'Notes');
    c.fillStyle = '#1c1b22';
    c.font = F(700, 30);
    c.fillText(REPO, 34, 108);
    [0.8, 0.62, 0.74].forEach((k, i) => rr(c, 34, 142 + i * 42, (w.w - 68) * k, 16, 8, '#cfced6'));
}
const W = {
    A: {w: 760, h: 520, a: [330, 300], b: [262, -770]},
    B: {w: 640, h: 470, a: [900, 370], b: [1045, -560]},
    C: {w: 430, h: 290, a: [620, 120]},
};
export function pos(k, t) {
    const w = W[k];
    if (!w.b) return w.a;
    const g = k == 'A' ? TL.grabA : TL.grabB,
        d = k == 'A' ? TL.dropA : TL.dropB;
    const u = io(seg(t, g, d)),
        r = io(seg(t, TL.stop + 0.0, TL.stop + 0.6));
    return [
        mix(mix(w.a[0], w.b[0], u), w.a[0], r) + Math.sin(u * Math.PI) * 40,
        mix(mix(w.a[1], w.b[1], u), w.a[1], r),
    ];
}
// menu anchor
const M = {x: 1100, y: 52, w: 560};
const MC = [M.x + 140, M.y + 190],
    row = n => [M.x + 478, M.y + 148 + n * 114];
export function cursor(t) {
    const pa = pos('A', t),
        pb = pos('B', t),
        ga = [W.A.a[0] + 300, W.A.a[1] + 28],
        gb = [W.B.a[0] + 260, W.B.a[1] + 28];
    const K = [
        [0, [980, 520]],
        [TL.menu, [980, 520]],
        [TL.click1 - 0.15, MC],
        [TL.click1 + 0.15, MC],
        [TL.click1 + 0.6, row(0)],
        [TL.hover2 - 0.2, row(0)],
        [TL.hover2 + 0.15, row(1)],
        [TL.hover3 - 0.2, row(1)],
        [TL.hover3 + 0.15, row(2)],
        [TL.back - 0.1, row(2)],
        [TL.back + 0.3, row(0)],
        [TL.click2 + 0.35, row(0)],
        [TL.grabA - 0.1, ga],
    ];
    if (t < TL.grabA - 0.1) {
        for (let i = 0; i < K.length - 1; i++)
            if (t <= K[i + 1][0]) {
                const u = io(seg(t, K[i][0], K[i + 1][0]));
                return [mix(K[i][1][0], K[i + 1][1][0], u), mix(K[i][1][1], K[i + 1][1][1], u)];
            }
    }
    if (t < TL.dropA) return [pa[0] + 300, pa[1] + 28];
    const da = [W.A.b[0] + 300, W.A.b[1] + 28],
        db = [W.B.b[0] + 260, W.B.b[1] + 28];
    if (t < TL.grabB - 0.03) {
        const u = io(seg(t, TL.dropA, TL.grabB - 0.03));
        return [mix(da[0], gb[0], u), mix(da[1], gb[1], u)];
    }
    if (t < TL.dropB) return [pb[0] + 260, pb[1] + 28];
    const e = [800, -215];
    if (t < TL.stop) {
        const u = io(seg(t, TL.dropB + 0.1, TL.dropB + 0.7));
        return [mix(db[0], e[0], u), mix(db[1], e[1], u)];
    }
    const u = io(seg(t, TL.stop, TL.stop + 0.7));
    return [mix(e[0], 980, u), mix(e[1], 520, u)];
}
const ico = {
    desk: 'M4 0h8a1.5 1.5 0 0 1 1.5 1.5v4A1.5 1.5 0 0 1 12 7H4a1.5 1.5 0 0 1-1.5-1.5v-4A1.5 1.5 0 0 1 4 0zM4 8.5h8a1 1 0 0 1 1 1V14h2v2H1v-2h2V9.5a1 1 0 0 1 1-1zM5 10.5V14h6v-3.5z',
    mir: 'M2 1h8a2 2 0 0 1 2 2v1.5h-2V3H2v6h2.5v2H2a2 2 0 0 1-2-2V3a2 2 0 0 1 2-2zM8 6h6a2 2 0 0 1 2 2v5a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2z',
    win: 'M3 1h10a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H3a2 2 0 0 1-2-2V3a2 2 0 0 1 2-2zM3 6v7h10V6z',
    off: 'M3 2h10a3 3 0 0 1 3 3v6a3 3 0 0 1-3 3H3a3 3 0 0 1-3-3V5a3 3 0 0 1 3-3zM3 4a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h10a1 1 0 0 0 1-1V5a1 1 0 0 0-1-1z',
    lob: 'M3.5 10.3V9a3.9 3.9 0 0 1 7.8 0H9.9a2.5 2.5 0 0 0-5 0v1.3a.7.7 0 0 1-1.4 0zM10.6 8a1.6 1.6 0 1 1 0 3.2a1.6 1.6 0 1 1 0-3.2z',
};
function icon(c, n, x, y, s, col) {
    c.save();
    c.translate(x, y);
    c.scale(s / 16, s / 16);
    c.fillStyle = col;
    c.fill(new Path2D(ico[n]), 'evenodd');
    c.restore();
}
// MENU: swap this one function when the real menu changes.
const hot = (n, t) => {
    const y = (cursor(t)[1] - M.y - 148) / 114;
    return t < TL.click1 + 0.3 ? 0 : cl(1.25 - Math.abs(y - n) * 1.6);
};
function menu(c, t) {
    const dim = io(seg(t, TL.click1 + 0.1, TL.click1 + 0.6)) * (1 - seg(t, TL.launch, TL.launch + 0.3));
    if (dim) {
        c.fillStyle = `rgba(5,8,25,${0.5 * dim})`;
        c.fillRect(LP.x, 40, LP.w, LP.h);
    }
    const o = out(seg(t, TL.menu, TL.menu + 0.3)) * (1 - seg(t, TL.launch + 0.05, TL.launch + 0.3));
    if (!o) return;
    const k = 0.92 + 0.08 * o;
    c.save();
    c.globalAlpha = o;
    c.translate(M.x + M.w, M.y);
    c.scale(k, k);
    c.translate(-M.w, 0);
    const v = io(seg(t, TL.click1 + 0.05, TL.click1 + 0.3)),
        H = mix(330, 452, v);
    c.save();
    c.shadowColor = 'rgba(0,0,0,.5)';
    c.shadowBlur = 40;
    rr(c, 0, 0, M.w, H, 38, '#36363a');
    c.restore();
    c.beginPath();
    c.roundRect(0, 0, M.w, H, 38);
    c.clip();
    const T = (s, x, y, sz, w = 600, col = '#fff') => {
        c.fillStyle = col;
        c.font = F(w, sz);
        c.fillText(s, x, y);
    };
    if (v < 1) {
        c.globalAlpha = o * (1 - v);
        [
            ['Wi-Fi', 'Home', 26, 38, 1],
            ['Bluetooth', 'On', 288, 38, 1],
            ['Cast', 'Off', 26, 144, 0],
            ['Dark Style', 'On', 288, 144, 1],
        ].forEach(([a, b, x, y, on]) => {
            const hot = a == 'Cast' && t > TL.click1 - 0.3;
            rr(c, x, y, 246, 88, 44, on ? '#1c71d8' : hot ? '#65656c' : '#505055');
            if (a == 'Cast') {
                icon(c, 'off', x + 24, y + 30, 30, '#fff');
                icon(c, 'lob', x + 24, y + 30, 30, '#fff');
            } else {
                c.fillStyle = '#fff';
                c.beginPath();
                c.arc(x + 39, y + 44, 12, 0, 7);
                c.fill();
            }
            T(a, x + 68, y + 40, 23, 700);
            T(b, x + 68, y + 68, 20, 400);
        });
        rr(c, 26, 262, 508, 14, 7, '#5a5a60');
        rr(c, 26, 262, 330, 14, 7, '#78aeed');
    }
    if (v > 0) {
        c.globalAlpha = o * v;
        T('Living Room TV', 34, 60, 28, 700);
        [
            ['desk', 'Extra desktop', 'An empty screen to drag windows to'],
            ['mir', 'Copy of the screen', 'The same as on the computer'],
            ['win', 'One window', 'Everything else stays private'],
        ].forEach(([i, a, b], n) => {
            const y = 88 + n * 114,
                k = hot(n, t),
                g = 6 * k;
            rr(
                c,
                20 - g,
                y - g / 2,
                520 + 2 * g,
                102 + g,
                22,
                `rgb(${mix(74, 28, k)},${mix(74, 113, k)},${mix(79, 216, k)})`,
            );
            if (n == 0 && t > TL.click2) {
                const q = seg(t, TL.click2, TL.click2 + 0.3);
                c.globalAlpha = o * (1 - q);
                c.lineWidth = 5;
                c.strokeStyle = '#fff';
                c.beginPath();
                c.roundRect(
                    20 - g - 14 * q,
                    y - g / 2 - 14 * q,
                    520 + 2 * g + 28 * q,
                    102 + g + 28 * q,
                    22 + 14 * q,
                );
                c.stroke();
                c.globalAlpha = o * v;
            }
            icon(c, i, 46, y + 33, 36, '#fff');
            T(a, 106, y + 45, 25, 700);
            T(b, 106, y + 76, 20, 400, '#ececf0');
        });
    }
    c.restore();
}
function top(c, t) {
    c.fillStyle = '#000';
    c.fillRect(LP.x, 0, LP.w, 40);
    c.fillStyle = '#fff';
    c.font = F(700, 20);
    c.textAlign = 'center';
    c.fillText('Dec 27  20:15', LP.x + LP.w / 2, 27);
    c.textAlign = 'right';
    const on = seg(t, TL.hit, TL.hit + 0.2) * (1 - seg(t, TL.stop, TL.stop + 0.2));
    if (on) {
        c.globalAlpha = on;
        rr(c, LP.x + LP.w - 330, 5, 212, 30, 15, '#ff9a3c');
        c.fillStyle = '#000';
        c.fillText('Living Room TV', LP.x + LP.w - 134, 27);
        icon(c, 'desk', LP.x + LP.w - 320, 11, 18, '#000');
        c.globalAlpha = 1;
    }
    c.textAlign = 'left';
    c.fillStyle = '#fff';
    for (let i = 0; i < 3; i++) {
        c.beginPath();
        c.arc(LP.x + LP.w - 90 + i * 30, 20, 7, 0, 7);
        c.fill();
    }
}
function arrow(c, t) {
    const [x, y] = cursor(t);
    let k = 1;
    for (const q of [TL.click1, TL.click2]) k -= 0.22 * Math.max(0, 1 - Math.abs(t - q) / 0.1);
    if ((t > TL.grabA && t < TL.dropA) || (t > TL.grabB && t < TL.dropB)) k = 0.88;
    c.save();
    c.translate(x, y);
    c.scale(2.5 * k, 2.5 * k);
    c.beginPath();
    c.moveTo(0, 0);
    c.lineTo(0, 17);
    c.lineTo(4.2, 13.2);
    c.lineTo(7, 19.5);
    c.lineTo(10, 18.2);
    c.lineTo(7.3, 12);
    c.lineTo(12.5, 12);
    c.closePath();
    c.fillStyle = '#111';
    c.fill();
    c.lineWidth = 1.6;
    c.strokeStyle = '#fff';
    c.lineJoin = 'round';
    c.stroke();
    c.restore();
}
export function draw(c, s, t, P, hit) {
    const z = c.canvas.width / s.w;
    c.save();
    c.setTransform(z, 0, 0, z, -s.x * z, -s.y * z);
    if (s === TV) {
        c.fillStyle = '#07070a';
        c.fillRect(s.x, s.y, s.w, s.h);
        const R = out(seg(t, TL.hit, TL.hit + 0.7)) * (1 - io(seg(t, TL.stop + 0.1, TL.stop + 0.6)));
        if (R <= 0) {
            c.restore();
            return;
        }
        c.save();
        c.beginPath();
        c.arc(hit[0], hit[1], R * 2100, 0, 7);
        c.clip();
        wall(c, s, P);
        c.restore();
        if (t < TL.hit + 0.8) {
            for (let i = 0; i < 3; i++) {
                c.strokeStyle = P.ball;
                c.globalAlpha = 1 - seg(t, TL.hit, TL.hit + 0.75);
                c.lineWidth = 26 - i * 7;
                c.beginPath();
                c.arc(hit[0], hit[1], Math.max(1, R * 2100 - i * 130), 0, 7);
                c.stroke();
            }
            c.globalAlpha = 1;
        }
        c.beginPath();
        c.arc(hit[0], hit[1], R * 2100, 0, 7);
        c.clip();
    } else wall(c, s, P);
    for (const [k, f] of [
        ['C', chat],
        ['A', editor],
        ['B', chart],
    ]) {
        const [x, y] = pos(k, t);
        if (y > s.y + s.h + 60 || y + W[k].h < s.y - 60) continue;
        c.save();
        c.translate(x, y);
        f(c, W[k], t);
        c.restore();
    }
    if (s === LP) {
        top(c, t);
        menu(c, t);
    }
    arrow(c, t);
    c.restore();
}
