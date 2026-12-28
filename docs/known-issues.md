# Known issues

All of these were found by reading the code and have not been seen on a real TV. The first two
were left alone because a fix could change how a TV that works now behaves.

## A paired AirPlay TV can ask for its PIN again

`Tv::new` in `src/airplay/tv.rs` asks the TV for `/info`, and goes on without it if the
request fails for any reason, a timeout too. The TV is then known only by its address, so
its saved keys are not found and pairing starts anew. A receiver by Apple is also treated
like one by somebody else.

Going on should be only for a TV that answers with an error. First find out whether some
TVs close the connection instead.

## The first answer to a search counts, even if it is incomplete

`discover` in `src/airplay/search.rs` and in `src/cast/mod.rs` keep the first
announcement of a device. `mdns-sd` can report one before its TXT record has come, and
once more after that. The device then has no model, its ID is its network name, and a
speaker can pass for a TV. AirPlay ignores the later announcement, and Cast lists the
device twice.

A later announcement of the same service should replace the earlier one.

## Our page on the TV can stay open if its script fails at the start

`receiver/load.js` closes the page when it is not complete after 30 seconds. It drops that
limit once `receiver.js` has loaded, even if `receiver.js` then fails before it sets limits of
its own. Nothing closes the page after that.

`receiver.js` should end the limit itself, right after `context.start()`. A TV may still have an
older `index.html` without `load.js`, so it has to work without that limit too. Everybody gets
the page from the same place, so this waits for the next change of the page.
