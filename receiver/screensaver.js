// SPDX-License-Identifier: GPL-3.0-only

// What the TV shows while nobody uses the computer: a ball is lobbed from screen to screen, and
// its last little hop draws the icon. Mostly black, and never twice in the same place, so that
// it leaves no marks on an OLED.
//
// `startScreensaver()` covers the page slowly, `stopScreensaver()` uncovers it at once and
// frees everything. Calling either one twice does no harm.
//
// Old syntax on purpose: TVs keep the browser they were sold with.
var startScreensaver, stopScreensaver
;(function () {
  var BLUE = [70, 140, 255], ORANGE = [255, 122, 60], PINK = [255, 70, 150]
  var VIOLET = [150, 90, 255], CYAN = [50, 205, 235], AMBER = [255, 180, 60]
  // The screen, and the ball that it catches.
  var PAIRS = [[BLUE, ORANGE], [VIOLET, CYAN], [PINK, AMBER], [CYAN, PINK], [ORANGE, VIOLET]]
  // In seconds: the hop inside a screen, the rest after it, a screen going out, the ball's trail,
  // and the way out of the picture before the ball comes back on the other side.
  var HOP = .95, REST = 2.6, FADE = 1.8, TRAIL = 1.3, AWAY = 1.5
  var MOST_PIXELS = 1920, FEWEST_PIXELS = 640

  function rgba(c, alpha) { return 'rgba(' + c[0] + ',' + c[1] + ',' + c[2] + ',' + alpha + ')' }
  function pale(c, by) { return c.map(function (v) { return Math.round(v + (255 - v) * by) }) }
  function between(a, b) { return a + Math.random() * (b - a) }
  function clamp(v) { return Math.max(0, Math.min(1, v)) }
  function ease(v) { v = clamp(v); return v * v * (3 - 2 * v) }
  function newCanvas(w, h) {
    var canvas = document.createElement('canvas')
    canvas.width = Math.ceil(w)
    canvas.height = Math.ceil(h)
    return canvas
  }

  // Every light is painted once and then only copied: a blur in every frame is too slow for a TV.
  // Each stop is a place, how strong it is, and how much white is in it.
  var LIGHTS = {
    ball: [[0, 1, .85], [.2, 1, .7], [.26, .8, .2], [.32, .4, 0], [.55, .12, 0], [1, 0, 0]],
    tube: [[0, 1, .6], [.1, .9, .4], [.2, .35, 0], [.45, .09, 0], [1, 0, 0]],
    haze: [[0, .3, 0], [.25, .19, 0], [.5, .085, 0], [.75, .022, 0], [1, 0, 0]]
  }
  function paintLight(kind, c) {
    var canvas = newCanvas(128, 128), g = canvas.getContext('2d')
    var fill = g.createRadialGradient(64, 64, 0, 64, 64, 64)
    LIGHTS[kind].forEach(function (s) { fill.addColorStop(s[0], rgba(pale(c, s[2]), s[1])) })
    g.fillStyle = fill
    g.fillRect(0, 0, 128, 128)
    return canvas
  }

  function neon(g, c, width, blur, draw) {
    g.lineJoin = 'round'
    g.shadowColor = rgba(c, 1)
    g.strokeStyle = g.fillStyle = rgba(c, .9)
    g.lineWidth = width
    g.shadowBlur = blur * 2.4
    draw()
    g.shadowBlur = blur * .7
    draw()
    g.shadowBlur = 0
    // Brighter towards the middle, without an edge between.
    for (var i = 1; i < 6; i++) {
      g.strokeStyle = g.fillStyle = rgba(pale(c, .16 * i), .5)
      g.lineWidth = width * (1 - i * .15)
      draw()
    }
  }

  // From here on, lengths are parts of the height of the picture. The icon has 512 units.
  function paintFrame(c, size, pixels) {
    var k = size * pixels / 512, canvas = newCanvas(560 * k, 470 * k), g = canvas.getContext('2d')
    g.translate(canvas.width / 2, canvas.height / 2)
    g.scale(k, k)
    neon(g, c, 15, 26 * k, function () {
      g.beginPath()
      g.moveTo(0, -105)
      g.arcTo(147, -105, 147, 105, 46)
      g.arcTo(147, 105, -147, 105, 46)
      g.arcTo(-147, 105, -147, -105, 46)
      g.arcTo(-147, -105, 147, -105, 46)
      g.closePath()
      g.stroke()
    })
    return { canvas: canvas, w: 560 / 512 * size, h: 470 / 512 * size }
  }
  function paintName(c, size, pixels) {
    var k = size * pixels, canvas = newCanvas(k * 7.4, k * 2.6), g = canvas.getContext('2d')
    g.font = '500 ' + k + 'px sans-serif'
    g.textAlign = 'center'
    g.textBaseline = 'middle'
    neon(g, c, 1, k * .28, function () {
      g.fillText('Screenlob', canvas.width / 2, canvas.height / 2)
    })
    return { canvas: canvas, w: 7.4 * size, h: 2.6 * size }
  }

  // The way of the ball in the icon, from its middle: up, over and down.
  var UP = 20, OVER = Math.PI * 67, DOWN = 14
  function hop(part) {
    var d = part * (UP + OVER + DOWN)
    if (d < UP) return [-80, 41 - d]
    d -= UP
    if (d < OVER) return [-13 - 67 * Math.cos(d / 67), 21 - 67 * Math.sin(d / 67)]
    return [54, 21 + d - OVER]
  }
  function hopped(since) { return (ease(since / HOP) + clamp(since / HOP)) / 2 }

  // Returns a function that draws the next frame, `passed` seconds after the last one.
  function lobbing(g, wide, pixels) {
    var lights = {}, now = 0, turn = 0, screens = [], trail = [], leaves = [-.1, .7], current

    function shine(kind, c, x, y, size, alpha) {
      if (alpha < .012) return
      var key = kind + c
      var light = lights[key] || (lights[key] = paintLight(kind, c))
      g.globalAlpha = Math.min(1, alpha)
      g.drawImage(light, x - size / 2, y - size / 2, size, size)
    }
    function put(painted, x, y, alpha) {
      if (alpha < .004) return
      g.globalAlpha = Math.min(1, alpha)
      g.drawImage(painted.canvas, x - painted.w / 2, y - painted.h / 2, painted.w, painted.h)
    }
    // A lit screen never stands quite still.
    function sway(s) { return now > s.caught ? .009 * Math.sin((now - s.caught) * 1.2) : 0 }

    function next() {
      var last = current, colors = PAIRS[turn % PAIRS.length], around = last && last.x > wide * .57
      var size = between(.48, .72), k = size / 512, y = between(.32, .68)
      var x = !last || around ? between(.17, .3) * wide
        : Math.min(wide * .84, last.x + between(.27, .42) * wide)
      if (last && !around && Math.abs(y - last.y) < .1) y = last.y + (last.y > .5 ? -.16 : .16)
      var named = turn++ % 3 === 0
      var from = around ? [-.12, between(.5, .8)] : leaves, to = [x - 80 * k, y + 41 * k]
      var top = Math.max(.07, Math.min(from[1], to[1]) - between(.24, .36))
      // As with a real throw, the time up and the time down follow from the height.
      var up = Math.sqrt(from[1] - top), down = Math.sqrt(to[1] - top)
      var thrown = now + (around ? AWAY : 0), flight = (up + down) * 1.45
      current = {
        x: x, y: y, size: size, color: colors[0], ball: colors[1],
        frame: paintFrame(colors[0], size, pixels),
        name: named && paintName(colors[0], size * .11, pixels),
        from: from, to: to, top: top, up: up, down: down,
        since: now, thrown: thrown, flight: flight, caught: thrown + flight
      }
      screens.push(current)
    }

    function ballAt(c) {
      var part
      if (now < c.thrown) {
        part = (now - c.since) / AWAY
        return [leaves[0] + (wide + .15 - leaves[0]) * part, leaves[1] - 1.5 * part + 1.25 * part * part]
      }
      if (now < c.caught) {
        part = (now - c.thrown) / c.flight
        var fall = part * (c.up + c.down) - c.up
        return [c.from[0] + (c.to[0] - c.from[0]) * part, c.top + fall * fall]
      }
      var at = hop(hopped(now - c.caught)), k = c.size / 512
      return [c.x + at[0] * k, c.y + at[1] * k + sway(c)]
    }

    // Equal steps make the trail glow evenly, however fast the ball is.
    function leaveTrail(ball, c) {
      var last = trail[trail.length - 1], steps = 1
      if (last && last.x - ball[0] > .3) last = null
      if (last && last.throwOf === c.ball) {
        var dx = ball[0] - last.x, dy = ball[1] - last.y
        steps = Math.max(1, Math.round(Math.sqrt(dx * dx + dy * dy) / .004))
      }
      for (var i = steps - 1; i >= 0; i--) {
        trail.push({
          x: ball[0] - (i && dx * i / steps), y: ball[1] - (i && dy * i / steps),
          at: now, throwOf: c.ball
        })
      }
    }

    function drawScreen(s) {
      var since = now - s.caught, k = s.size / 512
      var left = s.left === undefined ? 1 : 1 - ease((now - s.left) / FADE)
      var waits = ease((now - s.thrown + .4) / 1.6) * .2, lit = 0, y = s.y
      if (since > 0) {
        lit = ease(since / .35) * (.55 + .45 * Math.exp(-since * .9))
        // It gives way a little when the ball lands.
        y += .02 * Math.exp(-since * 4) * Math.sin(since * 13) + sway(s)
      }
      shine('haze', s.color, s.x, y, s.size * 2.7, lit * left * .75)
      put(s.frame, s.x, y, (waits + lit * .8) * left)
      if (since <= 0) return
      for (var i = 0, dots = Math.floor(hopped(since) * 54); i <= dots; i++) {
        var at = hop(i / 54)
        shine('tube', s.ball, s.x + at[0] * k, y + at[1] * k, 78 * k, .3 * left)
      }
      if (s.name) put(s.name, s.x, y + s.size * .335, ease(since - .9) * left * .75)
    }

    return function (passed) {
      now += passed
      if (!current || now > current.caught + HOP + REST) {
        if (current) {
          leaves = ballAt(current)
          current.left = now
        }
        next()
      }
      var c = current, ball = ballAt(c), landed = ease((now - c.caught) / HOP)
      if (now < c.caught) leaveTrail(ball, c)
      while (trail.length && now - trail[0].at > TRAIL) trail.shift()
      screens = screens.filter(function (s) { return s.left === undefined || now - s.left < FADE })

      screens.forEach(drawScreen)
      trail.forEach(function (p) {
        var fresh = 1 - (now - p.at) / TRAIL
        shine('tube', p.throwOf, p.x, p.y, .045 + .03 * fresh, fresh * fresh * .22)
      })
      shine('haze', c.ball, ball[0], ball[1], .42, .55)
      shine('ball', c.ball, ball[0], ball[1], .15 * (1 - .12 * landed) * (.6 + .8 * c.size), 1)
    }
  }

  // What belongs to a run goes away with it.
  var stop
  startScreensaver = function () {
    if (stop) return
    var width = Math.min(MOST_PIXELS, innerWidth), canvas = newCanvas(width, width * innerHeight / innerWidth)
    var g = canvas.getContext('2d'), draw = lobbing(g, canvas.width / canvas.height, canvas.height)
    var frame, last, frames = 0, slow = 0
    canvas.style.cssText = 'position:fixed;left:0;top:0;width:100vw;height:100vh;z-index:1;' +
      'background:#000;opacity:0;transition:opacity 1.5s'
    document.body.appendChild(canvas)

    function step(time) {
      frame = requestAnimationFrame(step)
      var passed = last === undefined ? 0 : (time - last) / 1000
      last = time
      // The first frame is there before the picture starts to go.
      if (frames === 1) canvas.style.opacity = 1
      // A TV that shows fewer than 25 frames in a second gets a smaller picture to draw.
      if (passed > .04) slow++
      if (++frames % 60 === 0) {
        if (slow > 30 && canvas.width > FEWEST_PIXELS) {
          canvas.height = Math.round(canvas.height * .7)
          canvas.width = Math.round(canvas.width * .7)
        }
        slow = 0
      }
      g.setTransform(1, 0, 0, 1, 0, 0)
      g.globalCompositeOperation = 'source-over'
      g.globalAlpha = 1
      g.fillStyle = '#000'
      g.fillRect(0, 0, canvas.width, canvas.height)
      // Lights add up.
      g.globalCompositeOperation = 'lighter'
      g.setTransform(canvas.height, 0, 0, canvas.height, 0, 0)
      draw(Math.min(.05, passed))
    }
    frame = requestAnimationFrame(step)

    stop = function () {
      cancelAnimationFrame(frame)
      document.body.removeChild(canvas)
      // Some browsers keep the memory of a canvas for a while, unless it is empty.
      canvas.width = canvas.height = 0
    }
  }
  stopScreensaver = function () {
    if (stop) stop()
    stop = null
  }
})()
