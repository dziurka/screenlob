# README animation

The source of `docs/images/screenlob.webp`, the animation at the top of the README. It's a 3D scene in [three.js](https://threejs.org) (MIT), rendered frame by frame in a headless browser.

- `screens.js`: what the laptop and the TV show. The menu is one function, `menu()`, so change that when the real menu changes. The timing is in `TL`.
- `scene.js`: the room, light, camera, ball and the neon sign with the address. Keep the address off the TV itself, or it looks like a watermark that Screenlob adds.
- `render.js`: renders the scene to files.

## Render it

You need Node.js, ffmpeg with WebP support, and the Inter and DejaVu Sans Mono fonts.

```sh
npm install
npx playwright install --with-deps chromium
npm run render
cp screenlob.webp ../images/
```

It takes about five minutes on four cores and writes `screenlob.webp` for the README and a sharper `screenlob.mp4`. If you change the timing in `TL`, change the moving parts listed at the top of `render.js` too.

To render only a few frames, run `node render.js 40 60`.
