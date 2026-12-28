# Helping with Screenlob

## Report your TV

This helps the most. I built Screenlob with one TV in the room, so I can't tell how it does on any other.

1. [Fill in a TV report](https://github.com/dziurka/screenlob/issues/new?template=tv-report.yml), whether it works or not.
2. I add the model to [the list in the README](README.md#will-it-work-for-me) with a link to your report. After one good report it says "Works". After a second person's, "Confirmed".
3. If you like, add the line yourself in a pull request, with a link to your report.

If another connection works better on your model, I can change what Screenlob picks for it. For that I need a report from somebody who tried both connections on that TV.

## Code

[docs/engine.md](docs/engine.md) explains how to build and test it.

1. For anything bigger than a small fix, open an issue or a discussion first, so you don't do the work for nothing.
2. One pull request, one change. You can have one open at a time.
3. Say how you tested it and on which TV. A change for a certain TV has to be tested on that TV.
4. You may use AI, but you have to understand the result and be able to explain it.
5. The automatic checks on your pull request start after I approve them.
6. `receiver/` is the page that TVs open. A change there reaches everybody as soon as it's merged, including people with an older Screenlob. It has to keep working with every released version, and the folder must not move.

Code, comments and documentation are in English. Your contribution is published under GPL-3.0-only, like the rest.

## Translations

Screenlob's menu follows the language of your system. If yours is missing, you get English.

To add a language:

1. Copy `extension/po/screenlob.pot` to `extension/po/xx.po`, where `xx` is your language's code, such as `da` or `pt`.
2. Translate it in [Poedit](https://poedit.net/), or in any text editor. Leave `%s` and `%d` as they are.
3. Add the code to `extension/po/LINGUAS`.
4. Open a pull request.

To correct a language, change its `.po` file and open a pull request. No native speaker has checked the first translations yet, so please fix whatever sounds wrong, even a single word.

Don't translate "Screenlob", "Google Cast" or "AirPlay".

## Security problems

Please don't open a public issue. [Report it privately](https://github.com/dziurka/screenlob/security/advisories/new).
