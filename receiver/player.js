// SPDX-License-Identifier: GPL-3.0-only

// Shows what the computer sends over WebRTC. Used by the receiver page in this folder and
// by the page that the engine serves itself.
//
// `link` is the way to the computer: `offer(description)` returns a promise of the answer,
// `say(what)` is for the log, `late()` asks for fewer pictures, and `lost()` is called when
// a connection that worked is gone.
//
// Old syntax on purpose: TVs keep the browser they were sold with.
var video = document.createElement('video'), sound = document.createElement('audio')
video.autoplay = video.muted = video.playsInline = sound.autoplay = true
var current
var SOUND_BUFFER = 80 // milliseconds

// What this browser can do. TVs differ a lot, and nobody can look inside them.
function abilities() {
  var found = { secure: window.isSecureContext, webcodecs: 'VideoDecoder' in window }
  try {
    found.webrtc = RTCRtpReceiver.getCapabilities('video').codecs.map(function (c) {
      return c.mimeType.slice(6) + (c.sdpFmtpLine ? ' ' + c.sdpFmtpLine : '')
    }).filter(function (c) { return !/^(rtx|red|ulpfec|flexfec)/i.test(c) })
  } catch (e) { found.webrtc = String(e) }
  found.media = ['avc1.64002a', 'avc1.640033', 'hvc1.1.6.L123.B0', 'vp09.00.41.08', 'av01.0.09M.08']
    .filter(function (c) {
      return window.MediaSource && MediaSource.isTypeSupported('video/mp4; codecs="' + c + '"')
    })
  return found
}

async function webrtc(link) {
  if (!window.RTCPeerConnection) throw new Error('no WebRTC in this browser')
  if (current) current.close()
  var pc = current = new RTCPeerConnection(), working = false
  var receiver = pc.addTransceiver('video', { direction: 'recvonly' }).receiver
  if ('playoutDelayHint' in receiver) receiver.playoutDelayHint = 0
  if ('jitterBufferTarget' in receiver) receiver.jitterBufferTarget = 0
  // Sound may come a little after the picture without anybody noticing, and a gap in it is
  // worse than one in the picture. So it alone gets time for hiccups of the network.
  var heard = pc.addTransceiver('audio', { direction: 'recvonly' }).receiver
  if ('playoutDelayHint' in heard) heard.playoutDelayHint = SOUND_BUFFER / 1000
  if ('jitterBufferTarget' in heard) heard.jitterBufferTarget = SOUND_BUFFER
  var candidates = 0, connected
  pc.onicecandidate = function (e) { if (e.candidate && e.candidate.candidate) candidates++ }
  pc.onicecandidateerror = function (e) { link.say({ candidate_error: e.errorText || e.errorCode }) }
  pc.ontrack = function (e) {
    // Two players on purpose: one would hold the picture back until the sound is there.
    if (e.track.kind === 'audio') {
      sound.srcObject = new MediaStream([e.track])
      hear(link)
      return
    }
    video.srcObject = new MediaStream([e.track])
    play(link)
  }
  var done = new Promise(function (resolve) { connected = resolve })
  pc.onconnectionstatechange = function () {
    link.say({ state: pc.connectionState })
    if (pc.connectionState === 'connected') connected(true)
    if (pc.connectionState === 'failed') connected(false)
    if (pc.connectionState === 'failed' || pc.connectionState === 'disconnected') {
      if (working && pc === current) link.lost()
      working = false
    }
  }
  await pc.setLocalDescription(await pc.createOffer())
  try {
    await pc.setRemoteDescription(await link.offer(pc.localDescription))
  } catch (e) {
    pc.close()
    throw e
  }
  setTimeout(connected, 8000, false)
  if (!await done) {
    var state = { ice: pc.iceConnectionState, gathering: pc.iceGatheringState, candidates: candidates }
    pc.close()
    video.srcObject = null
    throw new Error('not connected ' + JSON.stringify(state))
  }
  working = true
  measure(link, pc)
}

// Most browsers stay silent until somebody clicks. TVs do not mind.
function hear(link) {
  var playing = sound.play()
  if (!playing) return
  playing.catch(function (e) {
    link.say({ silent: e.message })
    window.onclick = window.onkeydown = function () { sound.play() }
  })
}

function play(link) {
  var playing = video.play()
  if (playing) playing.catch(function (e) { link.say({ error: 'play: ' + e.message }) })
}

// Asks the computer for fewer pictures while they are shown later and later. A browser does
// not skip those, since the next ones build on them, so it could only get further behind.
// Says nothing while all is well: every request takes time from a slow TV.
//
// `best` is how long it takes when all is well: the lowest middle value of a few pictures in a
// row. A single one is not enough, since browsers get one wrong now and then. A Samsung S90F
// must have had one on the screen before it was there, and then took all others for late, for
// minutes. `best` rises by 1 ms a second, in case the path itself got slower.
var best = Infinity, asked = 0, recent = [], judged = 0
function late(link, took) {
  var now = performance.now()
  recent.push(took)
  if (recent.length > 9) recent.shift()
  if (recent.length < 9) return
  var middle = recent.slice().sort(function (a, b) { return a - b })[4]
  best = Math.min(middle, best + (now - judged) / 1000)
  judged = now
  if (took < best + 100 || now - asked < 200) return
  asked = now
  link.late()
}

// Something of the TV's own may lie over the page, such as its menu or its screensaver. The
// browser then draws the page late or not at all, which says nothing about our connection.
// Not every TV lets the page notice: a Samsung S90F did not when its screensaver came.
var drawAsked = 0, drawn = 0
function covered() {
  if (document.visibilityState !== 'visible') return true
  return drawAsked > 0 && (drawn || performance.now()) - drawAsked > 500
}
function watchDrawing() {
  if (drawAsked && !drawn) return
  drawAsked = performance.now()
  drawn = 0
  requestAnimationFrame(function () { drawn = performance.now() })
}

function measure(link, pc) {
  // From the last packet of a picture arriving to the picture being on the screen.
  // Gaps are times between pictures on the screen that make motion look rough. A still
  // screen is repeated every 100 ms, which does not count.
  var shown = [], gaps = [], last = 0
  best = Infinity
  recent = []
  if (video.requestVideoFrameCallback) {
    var seen = function (now, frame) {
      if (pc !== current) return
      var gap = frame.expectedDisplayTime - last
      if (gap > 25 && gap < 95) gaps.push(Math.round(gap))
      last = frame.expectedDisplayTime
      if (frame.receiveTime) {
        shown.push(frame.expectedDisplayTime - frame.receiveTime)
        late(link, shown[shown.length - 1])
      }
      video.requestVideoFrameCallback(seen)
    }
    video.requestVideoFrameCallback(seen)
  }
  var old = {}
  var timer = setInterval(async function () {
    if (pc !== current || pc.connectionState === 'closed') return clearInterval(timer)
    var hidden = covered()
    watchDrawing()
    var all = await pc.getStats(), now = null, heard = {}
    all.forEach(function (s) {
      if (s.type !== 'inbound-rtp') return
      if (s.kind === 'video') now = s
      if (s.kind === 'audio') heard = s
    })
    if (!now) return
    var since = function (k) { return (now[k] || 0) - (old[k] || 0) }
    var each = function (k, n) { return n ? Math.round(since(k) / n * 10000) / 10 : null }
    var frames = since('framesDecoded')
    shown.sort(function (a, b) { return a - b })
    link.say({
      fps: frames, size: now.frameWidth + 'x' + now.frameHeight, decoder: now.decoderImplementation,
      buffer_ms: each('jitterBufferDelay', since('jitterBufferEmittedCount')),
      decode_ms: each('totalDecodeTime', frames),
      shown_ms: shown.length ? Math.round(shown[shown.length >> 1]) : null,
      shown_max_ms: shown.length ? Math.round(shown[shown.length - 1]) : null,
      lost: since('packetsLost'), dropped: since('framesDropped'), freezes: since('freezeCount'),
      gaps: gaps.length, gap_max_ms: Math.max.apply(null, gaps.concat(0)), covered: hidden,
      sound: {
        on: !sound.paused, packets: heard.packetsReceived, level: heard.audioLevel,
        made_up: heard.concealedSamples, played: heard.totalSamplesReceived,
        buffer_ms: heard.jitterBufferEmittedCount
          ? Math.round(heard.jitterBufferDelay / heard.jitterBufferEmittedCount * 1000) : null
      }
    })
    shown = []
    gaps = []
    old = now
  }, 1000)
}
