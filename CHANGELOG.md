# Changelog

The newest version is at the top. Dates are year-month-day.

## 1.0.0 (2026-12-28)

The first public release.

- Cast an extra desktop, a copy of the screen or one window to a TV from GNOME's
  Quick Settings. The sound plays on the TV or on the computer.
- Runs on GNOME 50 and 51, on x86_64 processors.
- Tested on one TV, a Samsung S90F. Please
  [report how it works on yours](https://github.com/dziurka/screenlob/issues/new?template=tv-report.yml).
- Apple TV support is experimental and hasn't been tested on a real one yet.

## Before 1.0.0

I tried these versions at home and never released them as packages. The tags point to the
commits they were built from.

## 0.5.2 (2026-12-28)

- The picture for the page on the TV always leaves from the same UDP port, so one firewall rule
  is enough.
- The installer names the ports the TV has to reach.

## 0.5.1 (2026-12-28)

- RustPlay is credited in About. I also used this version to try an update without logging out.

## 0.5.0 (2026-12-28)

- Updates start without logging out.
- The other monitors keep their scale when the extra desktop appears.
- Switching from the page to AirPlay no longer distorts the sound.
- Memory is freed when casting ends.
- The menu shows which connection Work and Film use.
- The engine is split into modules.

## 0.4.0 (2026-12-28)

- Work and Film modes, remembered for each TV.
- The page on the TV opens with Screenlob's own Cast app, no longer with DashCast.
- A spinner while the TV connects.
- The scale of the extra desktop can be set.
- Better picture and sound over AirPlay.
- A daily check for updates, which can be switched off.
- The menu is translated into 17 languages.

## 0.3 (2026-12-27)

- The connection can be changed while casting.
- TVs from other networks no longer show up on the tile.
- The installer and all texts are in English.
- New names for the extension and its D-Bus service, and a new icon.

## 0.2 (2026-12-23)

- Runs on GNOME 51 too.
- Picture quality settings, credits, and a button that removes Screenlob.
- The page for Screenlob's own Cast app, not in use yet.

## 0.1 (2026-12-23)

- The first version with a menu in Quick Settings and an installer. The engine could already cast
  over Google Cast, a web page and AirPlay.
