# Our own page on the TV

`receiver/` is what a Cast device opens when Screenlob starts on it: `index.html`, `receiver.js` and `player.js`, static files that show the name and then the picture. Google keeps a list of such apps. An app has an ID, and the ID stands for the address of the page.

Ours is `RECEIVER_APP` in `src/cast/mod.rs`, and the engine uses it unless told otherwise. Until Google has published it, it starts only on TVs that are registered for testing. DashCast is another way, for when ours does not work: that app opens a page that the engine serves itself. A program on the bus can choose with `receiver` in the options of `Start`, and on the command line there is `--receiver`, or `SCREENLOB_RECEIVER`. Each takes an ID, or `dashcast`.

## How it works

1. The engine starts the app over the Cast connection and says `start` twice a second until the page is loaded and answers.
2. The page sends its WebRTC offer over the same connection, and the engine answers there.
3. The picture and sound go straight from the computer to the TV over WebRTC.

A page from HTTPS may not fetch anything from a plain HTTP address, and it does not have to. Nothing about the picture passes through the server that hosts the page.

Checked on 2026-12-27 with Google's Cast library in desktop Chrome, the page on HTTPS and a pretend TV: `tools/fake_tv.py --receiver receiver --browser "some-browser --ignore-certificate-errors"`, and `--receiver SCRNLOB1` for `screenlob web`. Not yet on a TV.

## Who can watch

The engine opens no port for the page. The offer and answer go over the Cast connection, which is encrypted, and they carry the fingerprints of the keys for the picture, so only the page that made the offer can decode it. The page listens only to the computer that started it, which the Cast library names. That computer gives it a random secret, and only somebody with the same secret can take over, which the engine does when it comes back after a break. A `start` without a long secret is refused. If the page belongs to somebody else, the engine ends it and starts a new one. Somebody else on the network can still end the cast or start another, as with any Cast device.

If a TV does not say who started the page, the page listens to the first one who asks. Somebody on the same network who is faster than the engine could then show their own picture on the TV, or keep ours away. They could not see ours: the engine answers only the page, and only over its own connection to it. The engine logs who the page says started it, as `starter`.

**The engine does not check that the TV is the real one.** Any device on the local network that announces itself with the TV's ID, or takes over its address, can receive the picture and sound instead of the TV. Cast devices can prove that they are genuine, and the engine does not ask them to yet. So cast only on a network where you trust everybody.

With DashCast, the engine answers only the address of the TV, only while casting, and only to an address with a random code. Page and answers are not encrypted there, so somebody who can listen in on the network could read them.

## Hosting

Any HTTPS server that can serve three static files. While the app is not published, Google allows plain HTTP and an address inside the home network too.

GitHub Pages works from a public repository on a free account. With Pages set to the root of the main branch, the page is at `https://dziurka.github.io/screenlob/receiver/`, which is the address to register.

Google's rules ask for a few things that the page does (terms 3.4.1, 3.4.4, 3.4.7, 3.4.10):

- It shows the screen of the computer that started it. It opens no address, has no way to play a file, and its security policy allows no frames and no scripts but its own and Google's.
- The name dims after 5 seconds and moves every 10. The picture moves by a pixel once a minute.
- It closes after 30 seconds without a word from a computer, 35 seconds after the computer went away, and after a minute without a picture.
- It keeps nothing on the TV and writes nothing to the console.

If the page is down, no TV can start it, for anybody. A cast that already runs goes on. The engine gives up after 20 seconds and tries AirPlay, then plain Cast.

Everybody gets the same page whatever engine they have, so it must keep working with old engines. `VERSION` in `receiver.js` and `src/page.rs` goes up only when that is impossible.
