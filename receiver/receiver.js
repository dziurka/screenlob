// SPDX-License-Identifier: GPL-3.0-only

// The page a TV opens for Screenlob. It shows the screen of the computer that started it, and
// nothing else: it opens no address that it is told, and the only file it can play is a silent
// one of its own.
//
// It loads nothing from the computer. The two talk over the Cast connection, which is
// encrypted, and then the picture comes over WebRTC, which is encrypted for this one page.
//
// It keeps nothing on the TV and writes nothing to its console.
//
// Everybody gets this page from the same place, whatever version of the engine they have.
// So it has to keep working with every engine that says `start` with this version.
var VERSION = 1
// `src/cast/mod.rs` has it too.
var CHANNEL = 'urn:x-cast:io.github.dziurka.screenlob'
// In milliseconds: without a word from the computer, after it went away, and without a picture.
var UNASKED = 30000, AWAY = 35000, DARK = 60000
// The computer says it every 3 seconds while the screensaver should be there.
var RESTING = 10000

var context = cast.framework.CastReceiverContext.getInstance()
// Not `name`: the browser has one of its own, which only holds text.
var heading = document.querySelector('h1')
// Who we talk to, the start we answered, and what waits for an answer to its offer.
var sender, session, waiting, offers = 0
// Whoever knows it may take over from the one before. It comes from the computer that started us.
var secret
var leaving = {}

// Keeps the TV's screensaver away while the page is open, since a TV may not count our picture
// as something that plays. Nothing in the TV's settings changes, and it all ends with the page.
// Whether a TV does what it is asked is only seen on the TV, so the log says what it had to offer.
var began, lock
function awake(what) { link.say({ awake: what, minute: Math.round((Date.now() - began) / 6000) / 10 }) }
async function askToStayOn() {
  if (lock || !began || !navigator.wakeLock || document.visibilityState !== 'visible') return
  lock = true
  try {
    lock = await navigator.wakeLock.request('screen')
    lock.addEventListener('release', function () {
      lock = null
      awake('lock lost')
    })
    awake('lock')
  } catch (e) {
    lock = null
    awake('no lock: ' + e.name)
  }
}
function stayAwake() {
  if (began) return
  began = Date.now()
  awake({ lock: 'wakeLock' in navigator, webapis: 'webapis' in window, tizen: 'tizen' in window })
  askToStayOn()
  // For a while, to see in the log if pictures go on while something covers them.
  setInterval(function () {
    askToStayOn()
    if (Date.now() - began > 20 * 60000) return
    var shown = video.getVideoPlaybackQuality ? video.getVideoPlaybackQuality().totalVideoFrames : null
    awake({ visible: document.visibilityState, locked: !!lock, pictures: shown })
  }, 60000)
}
document.addEventListener('visibilitychange', function () {
  if (began) awake('page ' + document.visibilityState)
  askToStayOn()
})

// The wake lock did not keep the screensaver of a Samsung S90F away, but a film that plays did.
// So, if the engine asks for it, a silent film of ours plays below the picture, over and over.
// `quiet.mp4` is 10 minutes of slowly changing dark grey, made for this with ffmpeg.
//
// Two ways are being tried. In one the browser plays it, and nobody else learns of it. In the
// other it is Google's own player, which tells the TV and everybody on the network.
var film
function playAlong(withGoogle) {
  if (film) return
  film = document.createElement('video')
  film.loop = true
  film.style.cssText = 'left:40vw;top:40vh;width:20vw;height:20vh;z-index:-1'
  document.body.appendChild(film)
  var address = new URL('quiet.mp4', location.href).href, player = context.getPlayerManager()
  if (withGoogle) {
    playWithGoogle(player, address)
  } else {
    film.src = address
    film.play().then(function () { awake('film') }, noFilm)
  }
  setInterval(function () {
    awake({ player: player.getPlayerState(), film: Math.round(film.currentTime), paused: film.paused })
  }, 30000)
}
function noFilm(e) { awake('no film: ' + (e && (e.message || e.reason || e.type))) }
function playWithGoogle(player, address) {
  var messages = cast.framework.messages
  function ours() {
    var media = new messages.MediaInformation()
    media.contentId = media.contentUrl = address
    media.contentType = 'video/mp4'
    media.streamType = messages.StreamType.BUFFERED
    var request = new messages.LoadRequestData()
    request.media = media
    request.autoplay = true
    return request
  }
  // Google's player listens to anybody on the network. So whatever it is told to play becomes
  // our film, everything else that could start something is turned away, and it may open no
  // other address. `index.html` forbids the browser to open media from elsewhere, too.
  player.setMessageInterceptor(messages.MessageType.LOAD, function () { return ours() })
  ;['PRELOAD', 'QUEUE_LOAD', 'QUEUE_INSERT', 'QUEUE_UPDATE', 'LOAD_BY_ENTITY', 'RESUME_SESSION'].forEach(function (name) {
    var type = messages.MessageType[name]
    if (type) player.setMessageInterceptor(type, function () { return null })
  })
  player.setMediaPlaybackInfoHandler(function (request, config) {
    var media = request.media || {}
    return media.contentId === address && media.contentUrl === address ? config : null
  })
  player.setMediaElement(film)
  player.load(ours()).then(function () { awake('film') }, noFilm)
}

// While nobody uses the computer, it asks for the screensaver. Whatever goes wrong, the picture
// is what we go back to.
var resting, canRest = true
function rest(on) {
  clearTimeout(resting)
  if (!on || !canRest || !document.body.classList.contains('on')) return stopScreensaver()
  startScreensaver()
  resting = setTimeout(rest, RESTING, false)
}

// Every reason to leave has a time of its own.
function leaveIn(why, time) {
  stay(why)
  leaving[why] = setTimeout(function () { context.stop() }, time)
}
function stay(why) { clearTimeout(leaving[why]) }

function tell(message) {
  if (sender) context.sendCustomMessage(CHANNEL, sender, message)
}
var link = {
  say: function (what) { tell({ type: 'log', what: what }) },
  late: function () { tell({ type: 'late' }) },
  lost: function () { connect(session) },
  offer: function (description) {
    return new Promise(function (resolve, reject) {
      waiting = { id: ++offers, resolve: resolve, reject: reject }
      tell({ type: 'offer', id: offers, description: { type: description.type, sdp: description.sdp } })
      setTimeout(reject, 8000, new Error('no answer'))
    })
  }
}
window.onerror = function (message) {
  // It may have been the screensaver, which would fail again in every frame.
  canRest = false
  rest(false)
  link.say({ error: String(message) })
}

// Waits until there is something to see.
function picture() {
  return new Promise(function (resolve) {
    if (video.readyState >= 2) return resolve()
    video.addEventListener('loadeddata', resolve, { once: true })
  })
}

async function connect(of) {
  document.body.classList.remove('on')
  rest(false)
  leaveIn('dark', DARK)
  while (of === session) {
    try {
      await webrtc(link)
      await picture()
      if (of !== session) return
      document.body.classList.add('on')
      stay('dark')
      stayAwake()
      return
    } catch (e) {
      link.say({ webrtc_failed: e.message })
      await new Promise(function (resolve) { setTimeout(resolve, 500) })
    }
  }
}

// TVs put something of their own before the name that a computer gives itself.
function tail(id) { return String(id).split(/[:.]/).pop() }

function starterName() {
  var app = context.getApplicationData()
  return app && app.launchingSenderId
}

// Anybody on the network can talk to a Cast app. Only the computer that started it is heard.
function belongs(from, message) {
  if (typeof message.secret !== 'string' || message.secret.length < 32) return false
  if (secret) return message.secret === secret
  var starter = starterName()
  // One that does not say who started it leaves us with the first who asks. Somebody else
  // could then show their own picture here, or keep ours away, but not get to see ours.
  return !starter || from === starter || tail(from) === tail(starter)
}

context.addCustomMessageListener(CHANNEL, function (event) {
  var message = event.data
  if (!message) return
  if (message.type === 'start') {
    if (!belongs(event.senderId, message)) {
      return context.sendCustomMessage(CHANNEL, event.senderId, { type: 'busy' })
    }
    // The computer repeats it until it hears from us.
    if (message.session === session) return
    sender = event.senderId
    session = message.session
    secret = message.secret
    stay('unasked')
    stay('away')
    if (message.version !== VERSION) {
      leaveIn('dark', DARK)
      return tell({ type: 'unsupported', version: VERSION })
    }
    link.say({ browser: navigator.userAgent, screen: innerWidth + 'x' + innerHeight + '@' + devicePixelRatio })
    link.say({ starter: starterName() || null, sender: sender })
    link.say(abilities())
    connect(session)
    return
  }
  if (event.senderId !== sender) return
  if (message.type === 'screensaver') return rest(message.on === true)
  if (message.type === 'awake' && message.way === 'film') return playAlong(true)
  if (message.type === 'awake' && message.way === 'plain') return playAlong(false)
  if (!waiting || message.id !== waiting.id) return
  if (message.type === 'answer') waiting.resolve(message.description)
  if (message.type === 'refused') waiting.reject(new Error(message.why))
})

// The computer may come back after a break in the network, so do not leave at once.
context.addEventListener(cast.framework.system.EventType.SENDER_DISCONNECTED, function (event) {
  if (event.senderId !== sender) return
  rest(false)
  leaveIn('away', AWAY)
})

// What the TV itself says about us, in case it is more than the browser knows.
context.addEventListener(cast.framework.system.EventType.VISIBILITY_CHANGED, function (event) {
  if (began) awake('app ' + (event.isVisible ? 'visible' : 'hidden'))
})
context.addEventListener(cast.framework.system.EventType.STANDBY_CHANGED, function (event) {
  if (began) awake('standby ' + event.isStandby)
})

// Against burn-in. The name dims and keeps moving. A picture that nobody touches would leave
// a mark too, so it moves by a pixel or two, which is too little to notice.
setTimeout(function () { document.body.classList.add('dim') }, 5000)
setInterval(function () {
  heading.style.left = 30 + Math.random() * 40 + 'vw'
  heading.style.top = 15 + Math.random() * 70 + 'vh'
}, 10000)
var PATH = [[0, 0], [1, 0], [2, 0], [2, 1], [2, 2], [1, 2], [0, 2], [0, 1]], at = 0
setInterval(function () {
  at = (at + 1) % PATH.length
  video.style.left = PATH[at][0] - 1 + 'px'
  video.style.top = PATH[at][1] - 1 + 'px'
}, 60000)

var namespaces = {}
namespaces[CHANNEL] = cast.framework.system.MessageType.JSON
leaveIn('unasked', UNASKED)
// The Cast library knows only its own player, and would close the page while it shows ours.
// The times above are there instead.
context.start({ customNamespaces: namespaces, disableIdleTimeout: true, skipPlayersLoad: true })
// Not before the start, or the Cast library would take it for its own player.
document.body.appendChild(video)
