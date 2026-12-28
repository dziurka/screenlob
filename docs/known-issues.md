# Known issues

Both were found by reading the code and have not been seen on a real TV. They were left
alone because a fix could change how a TV that works now behaves.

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
