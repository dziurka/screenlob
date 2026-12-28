# Screenlob guide

- [Install](#install)
- [Show something on the TV](#show-something-on-the-tv)
- [Move windows to the TV](#move-windows-to-the-tv)
- [Change things while casting](#change-things-while-casting)
- [Work or watch](#work-or-watch)
- [Start with one click](#start-with-one-click)
- [When something doesn't work](#when-something-doesnt-work)
- [Get the log](#get-the-log)
- [Update or remove](#update-or-remove)

## Install

The one-line command is in the [README](../README.md#install). If you'd rather look at the script before running it:

1. Download the `screenlob-….tar.gz` file from [Releases](https://github.com/dziurka/screenlob/releases/latest).
2. Unpack it and open a terminal in the folder.
3. Read `install.sh`, then run `./install.sh`.
4. Follow the steps it prints at the end, or log out and back in once.

There should now be a **Cast** button in the menu in the top right corner of the screen.

## Show something on the TV

1. Turn the TV on. It has to be on the same network as the computer.
2. Open the menu in the top right corner and click the arrow next to **Cast**.
3. Click your TV.
4. Choose what to show:
   - **Extra desktop**: an empty screen to drag windows to
   - **Copy of the screen**: the same as on the computer
   - **One window**: you pick the window next

<img src="images/menu-tvs.png" width="360" alt="The Cast menu with two TVs to choose from, Bedroom TV and Living Room TV.">

The picture usually appears in a few seconds. While you're casting, the TV's name is in the top bar.

If the TV shows four digits, type them into the menu. You only do this once per TV.

Apple TV support is experimental. Nobody has tried Screenlob on a real one yet, and some may refuse the connection. The list marks them as **Experimental**. If you have one, please [tell me how it went](https://github.com/dziurka/screenlob/issues/new?template=tv-report.yml).

When you're done, open the menu and click **Stop Casting**. Windows from the extra desktop come back to your computer.

## Move windows to the TV

With **Extra desktop**, the TV is *above* your screen. Drag a window up past the top edge and it lands on the TV. The pointer goes there the same way.

If up feels wrong for where your TV stands, open **Casting Settings** and change **Position of the TV** to left, right or below. **Scale**, in the same place, makes everything on the TV larger or smaller. Both changes apply from the next cast.

<img src="images/settings.png" width="480" alt="Casting Settings: remembered TVs, the position of the TV, scale, sound, notifications and updates.">

## Change things while casting

Click the arrow next to **Cast** again.

<img src="images/menu-casting.png" width="360" alt="The menu while casting: buttons for Desktop, Copy and Window, then Sound: TV, Work (TV web browser) and Stop Casting.">

| You want to | Click |
| --- | --- |
| Show something else | **Desktop**, **Copy** or **Window** |
| Show a different window | **Window**, then pick it |
| Move the sound | **Sound: TV** or **Sound: computer** |
| Switch between working and watching | **Work** or **Film**, see [below](#work-or-watch) |
| Let notifications through during a copy | **Notifications: muted** |

Music keeps playing when you move the sound to the computer or change the connection. It pauses when you stop casting.

## Work or watch

Some TVs can receive the picture in more than one way. If yours can, there's a row that says **Work** in the menu while you're casting, with the connection in use in small letters behind it. Click the row to choose:

- **Work**: the fastest response to the mouse and keyboard. Screenlob starts with this one.
- **Film**: a smooth picture for watching.
- **Manual**: you choose the connection yourself.

Screenlob remembers the last choice for each TV. If yours has only one way to connect, you won't see the row.

## Start with one click

Leave **Remember my choice** ticked when you choose what to show. Next time, one click on **Cast** starts the same thing on the same TV, if it's on. If you chose **One window**, you go straight to picking the window.

To change that, or to be asked every time, open **Casting Settings** and look under **Remembered TVs**.

## When something doesn't work

**There's no Cast button.** Follow the steps the installer printed, or log out and back in. If it's still missing, open the Extensions app and check that extensions are switched on.

**The TV isn't on the list.** Check that it's on, and on the same network as the computer. Guest Wi-Fi usually keeps devices apart.

**The TV is on the list, but nothing appears.** Your firewall may be blocking it. It can also keep TVs off the list. Allow incoming UDP on port 5353 (finding TVs), 60000 (AirPlay) and 60001 (the TV's web browser).

With ufw (Ubuntu and others), which already lets 5353 through:

```sh
sudo ufw allow 60000:60001/udp
```

With firewalld (Fedora and others):

```sh
sudo firewall-cmd --permanent --add-port=5353/udp --add-port=60000-60001/udp
sudo firewall-cmd --reload
```

If you switched on **Use DashCast** in the settings, allow TCP port 8770 too.

**The picture stutters or falls behind.** The menu may suggest another connection. Click **Try** to switch to it, or **Keep** to stay with yours. Once you've tried it, **Keep** makes Screenlob remember the new connection for this TV, and **Back** returns to the one before. If you click neither, the new one lasts until you stop casting.

You can also open **Casting Settings** and, under **For the Curious**, set **Bitrate** to 6 Mbit/s. The new bitrate applies from the next cast. A network cable to the computer or the TV helps more than any setting.

**The pointer lags.** If the menu has the **Work** row, make sure it's set to **Work**. That's the connection with the fastest response.

**The sound stays on the computer.** Open the menu and click **Sound: computer**. If it says it's not available with this connection, switch to **Work** or **Film**.

**The menu says "Connection lost".** Screenlob keeps trying for 30 seconds. Click **Try Now** if you don't want to wait, or **Stop** to give up.

**The menu says the TV "seems to ask for a protection that Screenlob does not support".** Some devices may only accept an encrypted connection that Screenlob can't make. If your TV has another connection, choose it under **Manual**. If it's an Apple TV, please [report it](https://github.com/dziurka/screenlob/issues/new?template=tv-report.yml).

**Your TV isn't in the [list of tested TVs](../README.md#will-it-work-for-me).** It may still work. Please [report it](https://github.com/dziurka/screenlob/issues/new?template=tv-report.yml) either way. **Copy TV Details** in **Casting Settings** copies what the form asks for, without the name you gave the TV.

**None of this helps.** [Report the problem](https://github.com/dziurka/screenlob/issues/new/choose) with your TV's model, your GNOME version and the log.

## Get the log

Make the problem happen again, then run:

```sh
journalctl --user -b -t screenlob > screenlob-log.txt
journalctl --user -b -t gnome-shell | grep -i screenlob >> screenlob-log.txt
```

Read the file before you share it. It can contain the names of your devices and their addresses on your home network.

## Update or remove

Once a day, Screenlob asks GitHub whether there's a newer version. If there is, you get a notification: click **Update**. The new version starts by itself, after the cast if you're in the middle of one, so you don't have to log out. Your settings and remembered TVs stay.

To stop the daily check, switch off **Check for updates once a day** in **Casting Settings**. You can still update by hand:

```sh
~/.local/lib/screenlob/update.sh
```

To remove, open **Casting Settings** and click **Remove…** at the bottom, or run `~/.local/lib/screenlob/uninstall.sh`. The settings and remembered TVs go too. To keep them, add `--keep-settings` to the command.

## Good to know

Screenlob is for showing your own screen on your own devices. It does not play or unlock protected films. This program comes with absolutely no warranty.

Cast only on a network you trust. Screenlob does not check that a TV is genuine, so another device on the same network could pretend to be your TV and receive your picture and sound.

Screenlob is an independent project. It is not affiliated with, authorized or endorsed by Google, Apple or Samsung. The trademark credits are in the [README](../README.md#license).
