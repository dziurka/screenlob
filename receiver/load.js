// SPDX-License-Identifier: GPL-3.0-only

// Loads the rest of the page, one file after the other. A short break in the network can keep
// one out, so it asks for that one again.
//
// Without the Cast library, which comes from Google, no computer can reach the page or stop it,
// and the limits in `receiver.js` do not run yet. So there is a limit here too.
//
// Old syntax on purpose: TVs keep the browser they were sold with.
var FILES = [
  'https://www.gstatic.com/cast/sdk/libs/caf_receiver/v3/cast_receiver_framework.js',
  'player.js',
  'screensaver.js',
  'receiver.js'
]

var tooLong = setTimeout(function () {
  FILES = []
  // The Cast library leaves the same way.
  window.close()
}, 30000)

function loadNext() {
  if (!FILES.length) return clearTimeout(tooLong)
  var script = document.createElement('script')
  script.src = FILES[0]
  script.onload = function () {
    FILES.shift()
    loadNext()
  }
  script.onerror = function () { setTimeout(loadNext, 1000) }
  document.body.appendChild(script)
}
loadNext()
