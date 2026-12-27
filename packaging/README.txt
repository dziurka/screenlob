SCREENLOB: your computer's screen on your TV
============================================

You need GNOME 50 or 51 and an x86_64 processor. Everything goes into your home
folder. You do not need sudo.

To install or update:

    ./install.sh

Then log out and back in, or follow the steps it shows to start Screenlob without
logging out. The Screenlob button is in the menu in the top right corner.

To get the newest release later:

    ~/.local/lib/screenlob/update.sh

To remove it, at any time, use the button at the bottom of its preferences, or

    ~/.local/lib/screenlob/uninstall.sh

Add --keep-settings to keep your preferences and the TVs it knows.

If something does not work, these are the logs of the engine and the extension:

    journalctl --user -b -t screenlob
    journalctl --user -b -t gnome-shell | grep -i screenlob

Screenlob is free software under the GNU General Public License, version 3 only
(see LICENSE). What it is made of, and under which licences, is in credits.txt
and the LICENSE-* files. Home page: https://github.com/dziurka/screenlob

What is where:

    ~/.local/lib/screenlob                   engine, licences, uninstall script
    ~/.local/share/dbus-1/services           starts the engine when it is needed
    ~/.local/share/gnome-shell/extensions    the extension
    ~/.local/state/screenlob                 known TVs and their pairing
