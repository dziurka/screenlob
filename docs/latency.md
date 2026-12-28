# Where the delay comes from, and what helps

Research and measurements from 2026-12-22. The numbers come from a computer with a UHD 630 and from `fake_tv.py`, except those in the last section, which were measured on a Samsung S90F.

## The parts

| Part | Time | How we know |
| --- | --- | --- |
| Cursor moves, GNOME draws it, picture captured | 1.0 ms (p95 6-9) at 1080p60 | measured, headless GNOME 50.5, UHD 630 |
| ... and encoded | 3.4 ms at 1080p, 8.9 at 1440p, 17 at 4K | measured |
| Network | a few ms, with spikes on Wi-Fi | only measured against `fake_tv.py` |
| TV holds the picture (playout delay) | what we ask for: 120 ms by default. The S90F does not follow it, see the last section | protocol |
| The TV's panel | unknown | check Game Mode |

So the playout delay is what matters. Chrome asks for 200 ms (`kDefaultPlayoutDelay` in `components/mirroring/service/mirror_settings.h`); 400 ms is the protocol's own default. [Another Rust sender](https://github.com/peters/horizon/pull/1361) reports 100 ms working on a Sony Google TV at 720p30.

## Done: `--auto-delay`

Lowers the delay by 10 ms after 3 good seconds and raises it by 30 ms after a bad one. A second is bad when more than 1 picture in 20 is late, by the TV's event log or by our own arrival times plus 50 ms for decoding (Open Screen's receiver assumes the same). A delay that failed is not retried for a minute.

Against `fake_tv.py`, which takes 30 ms to decode, starting from 120 ms, 45 s runs:

| Network | Settles at | Late pictures |
| --- | --- | --- |
| 3 ms, 3% loss, virtual monitor 1080p60 | 80 ms | 0 of 2588 |
| 3 ms, 1% loss, 60 ms spike every 2 s, test picture 720p60 | 130-170 ms | 15 of 2377 |

It is off by default until a real TV has shown that it honours the change. The S90F does not. A TV that needs more than 50 ms to decode and keeps no event log would stutter without us knowing.

## Tried, no gain

- Virtual monitor at 120 Hz: same delay for single cursor moves.
- Faster encoder preset (target-usage 7): no faster at 1080p or 4K.
- HEVC at 4K: about 22 fps on UHD 630. H.264 keeps 60 fps.
- Sending the cursor apart from the picture: the TV's receiver has nothing to draw it with, and Mutter's cursor metadata mode loses frames ([mutter#5179](https://gitlab.gnome.org/GNOME/mutter/-/issues/5179)).

## Outside the program

- Cable for the TV or the computer beats everything else.
- NetworkManager scans for better access points every 300 s, or every 30 s on a weak signal, and each scan can stall the picture. Locking the connection to one BSSID turns that off, at the cost of roaming.
- Wi-Fi power saving can add spikes (`wifi.powersave = 2` turns it off).

## Next, in order

1. Offer again if the TV closes the session right after its app first starts (seen by the Rust sender above).
2. Lower the resolution, not only the bitrate, when the network stays bad. Chrome does.

## On the real TV (S90F, 2026-12-22)

A millisecond clock on the laptop, photographed together with the TV. 1080p60 H.264, frames delivered in about 2 ms.

| Asked delay | Shown behind the laptop |
|---|---|
| 50 ms | 514 to 520 ms (5 photos over 10 s) |
| 400 ms | 154 and 219 ms (2 photos, 3 s apart) |

The TV echoes the asked delay but does not follow it, and never reports a picture as late, so `--auto-delay` cannot learn from it. Why is unknown. In a 90 s run at 400 ms the cursor felt no better than before, so the two low readings may not last. Vivaldi felt the same as we do; Sunshine with the Moonlight app on the same TV did not lag. Hence `screenlob moonlight`.

One later run at 400 ms ended with nothing sent and 16 frames unanswered for at least two seconds, although the network was fine. Not explained yet.
