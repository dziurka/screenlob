// SPDX-License-Identifier: GPL-3.0-only
import * as T from 'three';
import {RoundedBoxGeometry as RB} from 'three/addons/geometries/RoundedBoxGeometry.js';
import {RectAreaLightUniformsLib} from 'three/addons/lights/RectAreaLightUniformsLib.js';
import {Reflector} from 'three/addons/objects/Reflector.js';
import {RoomEnvironment} from 'three/addons/environments/RoomEnvironment.js';
import {TV, LP, TL, seg, io, out, cl, draw, REPO} from './screens.js';
await Promise.all(['400', '500', '600', '700'].map(w => document.fonts.load(w + ' 20px Inter')));
const q = new URLSearchParams(location.search),
    night = q.get('s') !== 'day',
    RW = +(q.get('w') || 1920),
    RH = (RW * 9) / 16;
const P = night
    ? {
          wall: '#2a2350',
          desk: '#3a2a3f',
          lap: '#b9bac6',
          ball: '#ff6a3d',
          tv: ['#ff7a4d', '#a51f62', '#ffd08a'],
          lp: ['#2d5fb0', '#152a5c', '#8fc0ff'],
          env: 0.3,
          key: 0.75,
          keyc: '#8a9cff',
          glow: 1,
          pot: '#d9573a',
          leaf: '#2f7a5c',
      }
    : {
          wall: '#f2b33d',
          desk: '#f7ead2',
          lap: '#dcdde3',
          ball: '#e8452c',
          tv: ['#c2456b', '#7d2350', '#ff9ab0'],
          lp: ['#2d62ad', '#1d3f77', '#8fc0ff'],
          env: 0.55,
          key: 2.6,
          keyc: '#fff4e0',
          glow: 0.12,
          pot: '#24508f',
          leaf: '#2f7a4c',
      };
const r = new T.WebGLRenderer({antialias: true, preserveDrawingBuffer: true});
r.setSize(RW, RH);
r.shadowMap.enabled = true;
r.shadowMap.type = T.PCFSoftShadowMap;
r.toneMapping = T.ACESFilmicToneMapping;
r.toneMappingExposure = 1.1;
document.body.append(r.domElement);
RectAreaLightUniformsLib.init();
const S = new T.Scene(),
    cam = new T.PerspectiveCamera(33, 16 / 9, 0.1, 60);
const pm = new T.PMREMGenerator(r);
S.environment = pm.fromScene(new RoomEnvironment(), 0.04).texture;
S.environmentIntensity = P.env;
const mat = (c, ro = 0.6, m = 0) => new T.MeshStandardMaterial({color: c, roughness: ro, metalness: m});
const add = (g, m, x = 0, y = 0, z = 0, p = S) => {
    const o = new T.Mesh(g, m);
    o.position.set(x, y, z);
    o.castShadow = o.receiveShadow = true;
    p.add(o);
    return o;
};
add(new T.PlaneGeometry(30, 16), mat(P.wall, 0.9), 0, 4, -1.5);
add(new RB(9.6, 0.22, 3.6, 6, 0.08), mat(P.desk, night ? 0.28 : 0.5), 0, -0.11, 0.35);
const key = new T.DirectionalLight(P.keyc, P.key);
key.position.set(-4, 7, 6);
key.castShadow = true;
key.shadow.mapSize.set(2048, 2048);
key.shadow.radius = 7;
Object.assign(key.shadow.camera, {left: -6, right: 6, top: 6, bottom: -3});
key.shadow.bias = -0.0004;
S.add(key);
// tv
const tv = new T.Group();
tv.position.set(0, 2.78, -1.2);
S.add(tv);
add(new RB(4.16, 2.38, 0.1, 5, 0.045), mat('#111116', 0.35, 0.4), 0, 0, 0, tv);
const scr = (w, h, px, py) => {
    const c = document.createElement('canvas');
    c.width = px;
    c.height = py;
    const t = new T.CanvasTexture(c);
    t.colorSpace = T.SRGBColorSpace;
    t.anisotropy = 8;
    return {
        c,
        ctx: c.getContext('2d'),
        t,
        m: new T.Mesh(new T.PlaneGeometry(w, h), new T.MeshBasicMaterial({map: t, toneMapped: false})),
    };
};
const ts = scr(4.04, 2.2725, 1920, 1080);
ts.m.position.z = 0.052;
tv.add(ts.m);
const tl = new T.RectAreaLight('#ff6a7a', 0, 4, 2.2);
tl.position.set(0, 2.78, -1.1);
tl.lookAt(0, 1.2, 6);
S.add(tl);
// ambient glow behind the tv
const gc = document.createElement('canvas');
gc.width = gc.height = 256;
{
    const c = gc.getContext('2d'),
        g = c.createRadialGradient(128, 128, 20, 128, 128, 128);
    g.addColorStop(0, 'rgba(255,255,255,1)');
    g.addColorStop(0.45, 'rgba(255,255,255,.42)');
    g.addColorStop(1, 'rgba(255,255,255,0)');
    c.fillStyle = g;
    c.fillRect(0, 0, 256, 256);
}
const glow = new T.Mesh(
    new T.PlaneGeometry(9.5, 6.6),
    new T.MeshBasicMaterial({
        map: new T.CanvasTexture(gc),
        transparent: true,
        blending: T.AdditiveBlending,
        color: '#ff4f6e',
        opacity: 0,
        depthWrite: false,
    }),
);
glow.position.set(0, 2.78, -1.48);
S.add(glow);
// laptop
const L = new T.Group();
L.position.set(0, 0, 0.55);
S.add(L);
const al = mat(P.lap, 0.35, 0.75),
    kc = mat(night ? '#1c1c24' : '#33333c', 0.7);
add(new RB(2.2, 0.07, 1.42, 5, 0.03), al, 0, 0.045, 0.71, L);
const kg = new RB(0.125, 0.02, 0.1, 2, 0.008),
    ki = new T.InstancedMesh(kg, kc, 60);
{
    const m = new T.Matrix4();
    let i = 0;
    for (let y = 0; y < 4; y++)
        for (let x = 0; x < 14; x++)
            (m.setPosition(-0.95 + x * 0.146, 0.086, 0.2 + y * 0.122), ki.setMatrixAt(i++, m));
    ki.count = i;
}
ki.castShadow = true;
L.add(ki);
add(new RB(0.95, 0.02, 0.1, 2, 0.008), kc, 0, 0.086, 0.688, L);
add(new RB(0.7, 0.008, 0.46, 2, 0.004), mat(P.lap, 0.25, 0.7), 0, 0.082, 1.05, L);
const lid = new T.Group();
lid.position.set(0, 0.07, 0.02);
lid.rotation.x = -0.2;
L.add(lid);
add(new RB(2.2, 1.42, 0.045, 5, 0.02), al, 0, 0.71, -0.02, lid);
add(new RB(2.16, 1.38, 0.01, 3, 0.004), mat('#0b0b0e', 0.4), 0, 0.71, 0.004, lid);
const ls = scr(2.08, 1.3, 2880, 1800);
ls.m.position.set(0, 0.715, 0.0105);
lid.add(ls.m);
const ll = new T.RectAreaLight('#6aa0ff', night ? 2.2 : 0.4, 2, 1.2);
ll.position.set(0, 0.8, 0.5);
ll.lookAt(0, 0.2, 3);
S.add(ll);
// props
const pot = new T.Group();
pot.position.set(-3.0, 0, -0.15);
S.add(pot);
add(new T.CylinderGeometry(0.3, 0.22, 0.5, 40), mat(P.pot, 0.5), 0, 0.25, 0, pot);
const leafs = [];
for (let i = 0; i < 9; i++) {
    const g = new T.SphereGeometry(0.5, 24, 16);
    g.scale(0.26, 1, 0.07);
    g.translate(0, 0.5, 0);
    const o = add(g, mat(P.leaf, 0.55), 0, 0.45, 0, pot);
    o.rotation.set(0, i * 2.4, 0);
    o.rotateX(0.25 + 0.09 * i);
    o.scale.setScalar(1.05 - 0.05 * i);
    leafs.push(o);
}
const mug = add(new T.CylinderGeometry(0.17, 0.15, 0.34, 40), mat(P.ball, 0.35), 1.95, 0.17, 1.0);
add(new T.TorusGeometry(0.1, 0.03, 12, 30), mug.material, 0.19, 0, 0, mug);
add(new T.CircleGeometry(0.15, 30), mat('#2a150c', 0.2), 0, 0.172, 0, mug).rotation.x = -Math.PI / 2;
const SIGN = {x: -3.16, y: 2.95};
function spine(book) {
    const canvas = document.createElement('canvas');
    canvas.width = 1024;
    canvas.height = 96;
    const c = canvas.getContext('2d');
    c.font = '700 66px Inter';
    c.textAlign = 'center';
    c.fillStyle = '#2b2a31';
    c.fillText(REPO, 512, 70);
    const map = new T.CanvasTexture(canvas);
    map.colorSpace = T.SRGBColorSpace;
    map.anisotropy = 8;
    const label = new T.Mesh(
        new T.PlaneGeometry(0.88, 0.0825),
        new T.MeshStandardMaterial({map, transparent: true, roughness: 0.7})
    );
    label.position.z = 0.351;
    book.add(label);
}
[
    ['#24508f', 0.13],
    ['#e9e4da', 0.1],
    ['#c2456b', 0.12],
].reduce((y, [c, h], i) => {
    const b = add(new RB(1.0 - 0.06 * i, h, 0.7, 3, 0.02), mat(c, 0.7), 2.9, y + h / 2, -0.2);
    b.rotation.y = 0.12 - 0.15 * i;
    if (i === 1) spine(b);
    return y + h;
}, 0);
// the address as a neon sign on the wall: in the room, never on the TV, which adds nothing to the picture
{
    const canvas = document.createElement('canvas');
    canvas.width = 1400;
    canvas.height = 420;
    const c = canvas.getContext('2d');
    c.textAlign = 'center';
    // thin letters read as single tubes; each pass adds light, the last one is the white core
    for (const [blur, color] of [
        [60, '#37b6ff'],
        [24, '#37b6ff'],
        [8, '#8fe0ff'],
        [0, '#e9f9ff'],
    ]) {
        c.shadowBlur = blur;
        c.shadowColor = '#37b6ff';
        c.fillStyle = color;
        c.font = '500 104px Inter';
        c.fillText('github.com/', 700, 170);
        c.font = '500 142px Inter';
        c.fillText(REPO, 700, 325);
    }
    const map = new T.CanvasTexture(canvas);
    map.colorSpace = T.SRGBColorSpace;
    map.anisotropy = 8;
    const sign = new T.Mesh(
        new T.PlaneGeometry(2.0, 0.6),
        new T.MeshBasicMaterial({map, transparent: true, depthWrite: false, toneMapped: false})
    );
    sign.position.set(SIGN.x, SIGN.y, -1.42);
    S.add(sign);
    const halo = new T.Mesh(
        new T.PlaneGeometry(3.6, 2.2),
        new T.MeshBasicMaterial({
            map: glow.material.map,
            transparent: true,
            blending: T.AdditiveBlending,
            color: '#0a3a68',
            depthWrite: false,
        })
    );
    halo.position.set(SIGN.x, SIGN.y, -1.47);
    S.add(halo);
}
// soft contact shadows
const sc = document.createElement('canvas');
sc.width = sc.height = 128;
{
    const c = sc.getContext('2d');
    c.filter = 'blur(12px)';
    c.fillRect(28, 28, 72, 72);
}
const sm = new T.MeshBasicMaterial({
    map: new T.CanvasTexture(sc),
    transparent: true,
    opacity: 0.75,
    depthWrite: false,
});
for (const [x, z, w, d] of [
    [0, 1.26, 4.0, 2.6],
    [-3, -0.15, 1.05, 1.05],
    [1.95, 1, 0.75, 0.75],
    [2.9, -0.2, 1.9, 1.4],
]) {
    const o = new T.Mesh(new T.PlaneGeometry(w, d), sm);
    o.rotation.x = -Math.PI / 2;
    o.position.set(x, 0.003, z);
    S.add(o);
}
// blurred reflection in the desk top
const RS = {
    name: 'Gloss',
    uniforms: {color: {value: null}, tDiffuse: {value: null}, textureMatrix: {value: null}},
    vertexShader: `uniform mat4 textureMatrix;varying vec4 vUv;varying vec3 w;void main(){vUv=textureMatrix*vec4(position,1.);w=(modelMatrix*vec4(position,1.)).xyz;gl_Position=projectionMatrix*modelViewMatrix*vec4(position,1.);}`,
    fragmentShader: `uniform sampler2D tDiffuse;varying vec4 vUv;varying vec3 w;void main(){vec2 u=vUv.xy/vUv.w;vec3 s=vec3(0.);float n=0.;for(int i=-3;i<=3;i++)for(int j=-6;j<=6;j++){float k=exp(-float(i*i)/5.-float(j*j)/16.);s+=k*min(texture2D(tDiffuse,u+vec2(float(i)*.0035,float(j)*.0055)).rgb,vec3(1.));n+=k;}float f=pow(1.-max(normalize(cameraPosition-w).y,0.),4.);gl_FragColor=vec4(s/n*(.1+.55*f),1.);
#include <colorspace_fragment>
}`,
};
const refl = new Reflector(new T.PlaneGeometry(9.5, 3.5), {
    textureWidth: 640,
    textureHeight: 360,
    shader: RS,
    multisample: 0,
});
refl.material.transparent = true;
refl.material.blending = T.AdditiveBlending;
refl.material.depthWrite = false;
refl.rotation.x = -Math.PI / 2;
refl.position.set(0, 0.006, 0.35);
S.add(refl);
// ball
const ball = add(
    new T.SphereGeometry(0.17, 40, 30),
    new T.MeshStandardMaterial({
        color: P.ball,
        roughness: 0.35,
        emissive: P.ball,
        emissiveIntensity: night ? 0.9 : 0.15,
    }),
);
const bl = new T.PointLight(P.ball, 0, 4, 1.6);
S.add(bl);
const trail = [];
for (let i = 0; i < 44; i++) {
    const o = new T.Mesh(
        new T.SphereGeometry(0.15, 20, 14),
        new T.MeshBasicMaterial({
            color: night ? '#ff9a5c' : '#ffffff',
            transparent: true,
            opacity: 0,
            depthWrite: false,
        }),
    );
    S.add(o);
    trail.push(o);
}
const A = new T.Vector3(0.75, 1.25, 0.6),
    B = new T.Vector3(0.35, 2.72, -1.05);
const at = u =>
    new T.Vector3(
        A.x + (B.x - A.x) * u + Math.sin(u * Math.PI) * 0.35,
        A.y + (B.y - A.y) * u + 4 * u * (1 - u) * 0.62,
        A.z + (B.z - A.z) * u + Math.sin(u * Math.PI) * 0.55,
    );
const hit = [TV.x + TV.w / 2 + (B.x / 4.04) * TV.w, -TV.h / 2 - ((B.y - 2.78) / 2.2725) * TV.h];
const v = (a, b, c) => new T.Vector3(a, b, c);
const C = {
    near: [v(0.55, 1.15, 3.75), v(0.22, 0.8, 0.5)],
    menu: [v(0.78, 1.12, 2.0), v(0.5, 0.98, 0.35)],
    wide: [v(1.0, 2.05, 7.6), v(0, 1.84, -0.3)],
    push: [v(-0.6, 2.0, 7.0), v(-0.3, 1.95, -0.4)],
};
window.render = t => {
    draw(ts.ctx, TV, t, P, hit);
    ts.t.needsUpdate = true;
    draw(ls.ctx, LP, t, P, hit);
    ls.t.needsUpdate = true;
    const on = out(seg(t, TL.hit, TL.hit + 0.5)) * (1 - io(seg(t, TL.stop + 0.1, TL.stop + 0.6)));
    tl.intensity = on * (night ? 5 : 0.7);
    glow.material.opacity = on * 0.8 * P.glow;
    const a = io(seg(t, TL.launch - 0.3, TL.hit - 0.1)),
        b = io(seg(t, TL.hit + 0.3, TL.stop)),
        z = io(seg(t, TL.stop, TL.end - 0.05));
    const m = io(seg(t, TL.click1 + 0.05, TL.click1 + 0.9));
    const p = C.near[0].clone().lerp(C.menu[0], m).lerp(C.wide[0], a).lerp(C.push[0], b).lerp(C.near[0], z),
        l = C.near[1].clone().lerp(C.menu[1], m).lerp(C.wide[1], a).lerp(C.push[1], b).lerp(C.near[1], z);
    cam.position.copy(p);
    cam.lookAt(l);
    const u = seg(t, TL.launch, TL.hit),
        f = u * 0.82 + 0.18 * u * u,
        vis = u > 0 && u < 1;
    ball.visible = vis;
    ball.position.copy(at(f));
    const pop = back2(cl(u * 7));
    ball.scale.setScalar(pop);
    bl.position.copy(ball.position);
    bl.intensity = vis ? (night ? 7 : 0.6) : 0;
    trail.forEach((o, i) => {
        const w = f - (i + 1) * 0.008;
        o.visible = u > 0 && w > 0 && t < TL.hit + 0.35;
        o.position.copy(at(Math.min(1, w)));
        o.scale.setScalar(1 - i / 48);
        o.material.opacity = 0.16 * (1 - i / 44) * (1 - seg(t, TL.hit, TL.hit + 0.3));
    });
    const h = t - TL.hit,
        wob = h > 0 ? Math.exp(-h * 4.5) * Math.sin(h * 22) : 0;
    tv.rotation.x = -0.05 * wob;
    tv.position.z = -1.2 - 0.05 * wob;
    const k = t - TL.launch,
        sq = k > -0.0 ? Math.exp(-k * 7) * Math.sin(k * 26) : 0;
    lid.rotation.x = -0.2 - 0.05 * sq;
    pot.rotation.z = 0.02 * Math.sin((t * 2 * Math.PI) / TL.end) + 0.03 * wob;
    r.render(S, cam);
};
const back2 = x => (x >= 1 ? 1 : 1 + 2.7 * (x - 1) ** 3 + 1.7 * (x - 1) ** 2);
// one finished frame: shutter samples averaged, then bloom and a light vignette
const mk = (w, h) => {
    const c = document.createElement('canvas');
    c.width = w;
    c.height = h;
    return c;
};
const O = mk(RW, RH),
    ox = O.getContext('2d'),
    Q = mk(RW / 4, RH / 4),
    qx = Q.getContext('2d'),
    Q2 = mk(RW / 4, RH / 4),
    q2 = Q2.getContext('2d');
window.shoot = (t, n) => {
    ox.globalCompositeOperation = 'source-over';
    for (let i = 0; i < n; i++) {
        render((t + (n > 1 ? (i / n - 0.5) * 0.012 : 0) + TL.end) % TL.end);
        ox.globalAlpha = 1 / (i + 1);
        ox.drawImage(r.domElement, 0, 0);
    }
    ox.globalAlpha = 1;
    qx.globalCompositeOperation = 'source-over';
    qx.drawImage(O, 0, 0, Q.width, Q.height);
    qx.globalCompositeOperation = 'multiply';
    qx.drawImage(O, 0, 0, Q.width, Q.height);
    q2.filter = 'blur(' + RW / 110 + 'px)';
    q2.drawImage(Q, 0, 0);
    ox.globalCompositeOperation = 'lighter';
    ox.globalAlpha = 0.12;
    ox.drawImage(Q2, 0, 0, RW, RH);
    ox.globalAlpha = 1;
    ox.globalCompositeOperation = 'multiply';
    const g = ox.createRadialGradient(RW / 2, RH / 2, RH * 0.45, RW / 2, RH / 2, RW * 0.62);
    g.addColorStop(0, '#fff');
    g.addColorStop(1, '#8f8fa6');
    ox.fillStyle = g;
    ox.fillRect(0, 0, RW, RH);
    return O.toDataURL('image/jpeg', 0.95);
};
window.DUR = TL.end;
window.ready = 1;
render(+(q.get('t') || 0));
