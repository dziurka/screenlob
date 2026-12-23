# Our own page on the TV

`receiver/` is what a Cast device opens when Screenlob starts on it: `index.html` and `player.js`, static files that show the name and then the picture. Google keeps a list of such apps. An app has an ID, and the ID stands for the address of the page.

Until there is an ID, DashCast opens a page that the engine serves itself. To use our own app, put the ID in `RECEIVER_APP` in `src/cast/mod.rs`. To try one without building, set `SCREENLOB_RECEIVER` to the ID, or to `dashcast` to go back.

## How it works

1. The engine starts the app over the Cast connection and says `start` twice a second until the page is loaded and answers.
2. The page sends its WebRTC offer over the same connection, and the engine answers there.
3. The picture and sound go straight from the computer to the TV over WebRTC.

A page from HTTPS may not fetch anything from a plain HTTP address, and it does not have to. Nothing about the picture passes through the server that hosts the page.

Checked on 2026-12-23 with Google's Cast library in desktop Chrome, the page on HTTPS and a pretend TV: `tools/fake_tv.py --receiver receiver --browser "some-browser --ignore-certificate-errors"`, and `SCREENLOB_RECEIVER=SCRNLOB1` for the engine. Not yet on a TV.

## Who can watch

The engine opens no port for the page. The offer and answer go over the Cast connection, which is encrypted, and they carry the fingerprints of the keys for the picture, so only the page that made the offer can decode it. Somebody else on the network can still end the cast or start another, as with any Cast device.

What is left: the engine does not check that the TV is the real one, so a device that takes over the TV's address could get the picture.

With DashCast, the engine answers only the address of the TV, only while casting, and only to an address with a random code. Page and answers are not encrypted there, so somebody who can listen in on the network could read them.

## Hosting

Any HTTPS server that can serve two static files. While the app is not published, Google allows plain HTTP and an address inside the home network too.

GitHub Pages works from a public repository on a free account. With Pages set to the root of the main branch, the page would be at `https://dziurka.github.io/screenlob/receiver/`.

If the page is down, no TV can start it, for anybody. A cast that already runs goes on. The engine gives up after 20 seconds and tries AirPlay, then plain Cast.

Everybody gets the same page whatever engine they have, so it must keep working with old engines. `VERSION` in `index.html` and `src/page.rs` goes up only when that is impossible.
