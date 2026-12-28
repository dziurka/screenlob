#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Writes data/credits.txt: the open source software in and around the engine, with the
licences in full. Run it again after changing the dependencies. Fails if a licence is new,
so that somebody looks at whether it goes with the GPL 3.
"""
import json
import os
import re
import subprocess
import sys
import tomllib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
# Each of these may be combined into a program under the GPL 3.
FINE = {"MIT", "MIT-0", "Apache-2.0", "ISC", "BSD-2-Clause", "BSD-3-Clause", "Unicode-3.0", "Unlicense", "Zlib",
        "0BSD", "CC0-1.0", "Apache-2.0 WITH LLVM-exception"}
LINE = "=" * 78

MIT = """Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE."""

BASED_ON = [
    ("Open Screen", "BSD-3-Clause", "https://chromium.googlesource.com/openscreen/",
     "the Cast protocol and its live streaming"),
    ("Moonshine", "BSD-2-Clause", "https://github.com/hgaiser/moonshine", "the Moonlight protocol"),
    ("omarchy-airplay", "MIT OR Apache-2.0, used under MIT", "https://github.com/jonspinks/omarchy-airplay",
     "the AirPlay protocol"),
    ("RustPlay", "GPL-3.0-or-later", "https://github.com/alvarilloo/rustplay",
     "what an Apple TV needs over AirPlay (Copyright (C) 2026 The RustPlay contributors)"),
]
# Read to learn how a protocol works, with no code taken from it.
LEARNED_FROM = [
    ("moonlight-common-c", "GPL-3.0", "https://github.com/moonlight-stream/moonlight-common-c",
     "message formats and constants of the Moonlight protocol"),
    ("doubletake", "LGPL-3.0-or-later", "https://github.com/omarroth/doubletake",
     "how to keep the sound steady over AirPlay"),
]
# Where in src the code after them is, and the feature that builds it. A part can be deleted
# once Cargo.toml no longer has its feature in `default`; see README.md.
PARTS = [
    ("cast", None, ["Open Screen"]),
    ("moonlight", None, ["Moonshine", "moonlight-common-c"]),
    ("airplay", "airplay", ["omarchy-airplay", "RustPlay", "doubletake"]),
    ("airplay/appletv.rs", "appletv", ["RustPlay"]),
]
# Installed separately, by the Linux distribution, and not part of our package.
AROUND = [
    ("GStreamer core and gst-plugins-base", "LGPL-2.1-or-later", "https://gstreamer.freedesktop.org",
     "app, videoconvertscale, audioconvert, audioresample, opus, videotestsrc, pango"),
    ("gst-plugins-good", "LGPL-2.1-or-later", "https://gstreamer.freedesktop.org", "pulseaudio, videocrop, vpx"),
    ("gst-plugins-bad", "LGPL-2.1-or-later", "https://gstreamer.freedesktop.org",
     "va, for Intel and AMD graphics; nvcodec, for NVIDIA, which needs NVIDIA's own driver"),
    ("gst-plugins-ugly", "LGPL-2.1-or-later; the x264 plugin as a whole is GPL", "https://gstreamer.freedesktop.org",
     "x264, when the graphics card cannot encode"),
    ("PipeWire and its GStreamer plugin", "MIT", "https://pipewire.org", "screen pictures and sound"),
    ("x264", "GPL-2.0-or-later", "https://www.videolan.org/developers/x264.html", "H.264 encoder"),
    ("libvpx", "BSD-3-Clause", "https://chromium.googlesource.com/webm/libvpx", "VP8 and VP9 encoder"),
    ("Opus", "BSD-3-Clause", "https://opus-codec.org", "sound encoder"),
    ("libva", "MIT", "https://github.com/intel/libva", "encoding on the graphics card"),
    ("PulseAudio client library", "LGPL-2.1-or-later", "https://www.freedesktop.org/wiki/Software/PulseAudio/",
     "sound recording"),
    ("GLib", "LGPL-2.1-or-later", "https://gitlab.gnome.org/GNOME/glib", "what GStreamer is built on"),
    ("GNOME Shell and Mutter", "GPL-2.0-or-later", "https://gitlab.gnome.org/GNOME/mutter",
     "screen capture and the extra monitor, over D-Bus"),
    ("DashCast", "MIT", "https://github.com/madmod/dashcast",
     "runs on the TV, not on this computer, and opens our page there"),
]


def left_out():
    """The projects that need no credit, as the part after them was deleted on purpose."""
    with open(os.path.join(ROOT, "Cargo.toml"), "rb") as f:
        features = tomllib.load(f)["features"]["default"]
    names = set()
    for path, feature, projects in PARTS:
        if os.path.exists(os.path.join(ROOT, "src", path)):
            continue
        if feature is None or feature in features:
            sys.exit(f"src/{path} is missing. If it was moved, say so in PARTS, or these lose their credit: "
                     f"{', '.join(projects)}")
        names.update(projects)
    return names


def metadata():
    out = subprocess.run(["./dev", "metadata", "--format-version", "1", "--locked", "--filter-platform",
                          "x86_64-unknown-linux-gnu"], cwd=ROOT, capture_output=True, text=True, check=True).stdout
    return json.loads(out[out.index("{"):])


def linked(data):
    """The crates that end up in the program, without those that only build it."""
    packages = {p["id"]: p for p in data["packages"]}
    nodes = {n["id"]: n for n in data["resolve"]["nodes"]}
    root = data["resolve"]["root"]
    seen, todo = set(), [root]
    while todo:
        at = todo.pop()
        if at in seen:
            continue
        seen.add(at)
        todo += [d["pkg"] for d in nodes[at]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    seen.discard(root)
    return sorted((packages[i] for i in seen), key=lambda p: (p["name"], p["version"]))


def licence_texts(package):
    licence = package["license"].replace("/", " OR ")
    folder = os.path.dirname(package["manifest_path"]).replace("/src/.cargo-home", os.path.join(ROOT, ".cargo-home"))
    names = sorted(n for n in os.listdir(folder) if re.match(r"(?i)(licen[cs]e|copying|copyright|notice|unlicense)", n)
                   and os.path.isfile(os.path.join(folder, n)))
    # Where we may choose, MIT is the shortest.
    if " AND " not in licence and "MIT" in licence.split(" OR "):
        names = [n for n in names if "mit" in n.lower()] or names
    texts = []
    for name in names:
        with open(os.path.join(folder, name), encoding="utf-8", errors="replace") as f:
            texts.append(f.read().replace("\r", "").strip())
    return texts


def main():
    without = left_out()
    based_on = [b for b in BASED_ON if b[0] not in without]
    learned_from = [b for b in LEARNED_FROM if b[0] not in without]
    crates = linked(metadata())
    unknown = {}
    for p in crates:
        parts = re.split(r" (?:OR|AND) |/", (p["license"] or "none").replace("(", "").replace(")", ""))
        if not all(part.strip() in FINE for part in parts):
            unknown[p["name"]] = p["license"]
    if unknown:
        sys.exit(f"look at these licences first: {unknown}")

    out = ["Screenlob engine: the open source software it uses", "",
           "Screenlob is free software under the GNU General Public License, version 3 only.",
           "Thank you to everybody who made what is listed here.", "",
           "1. What parts of the engine were written after",
           "2. Rust libraries inside the program",
           "3. Software it works with, installed separately",
           "4. The licences in full", ""]
    entry = lambda name, licence, link, what: [name, f"    Licence: {licence}", f"    {link}", f"    {what}", ""]
    out += [LINE, "1. What parts of the engine were written after", LINE, ""]
    for item in based_on:
        out += entry(*item)
    out += ["No code comes from these, only knowledge of the protocol:", ""]
    for item in learned_from:
        out += entry(*item)
    out += [LINE, "2. Rust libraries inside the program", LINE, ""]
    out += ["Rust standard library", "    Licence: MIT OR Apache-2.0", "    https://github.com/rust-lang/rust", ""]
    for p in crates:
        link = p["repository"] or p["homepage"] or f"https://crates.io/crates/{p['name']}"
        out += [f"{p['name']} {p['version']}", f"    Licence: {p['license']}", f"    {link}", ""]
    out += [LINE, "3. Software it works with, installed separately", LINE, ""]
    for item in AROUND:
        out += entry(*item)

    texts = {}

    def add(text, name):
        found = texts.setdefault(" ".join(text.split()), (text, []))
        if name not in found[1]:
            found[1].append(name)

    for name, file in (("Open Screen", "LICENSE-openscreen"),
                       ("Moonshine", "LICENSE-moonshine"), ("omarchy-airplay", "LICENSE-omarchy-airplay")):
        if name in without:
            continue
        with open(os.path.join(ROOT, file), encoding="utf-8") as f:
            add(f.read().strip(), name)
    add(f"Copyright (c) The Rust Project Contributors\n\n{MIT}", "Rust standard library")
    missing = []
    for p in crates:
        name = f"{p['name']} {p['version']}"
        found = licence_texts(p)
        if not found:
            assert "MIT" in p["license"], f"{name} has no licence text"
            missing.append(name)
            who = ", ".join(re.sub(r"\s*<.*?>", "", a) for a in p["authors"]) or f"the authors of {p['name']}"
            found = [f"Copyright (c) {who}\n\n{MIT}"]
        for text in found:
            add(text, name)
    out += [LINE, "4. The licences in full", LINE, "",
            "The text of the GPL 3 itself is in the file LICENSE.", ""]
    for text, names in texts.values():
        out += [LINE, "For: " + ", ".join(names), LINE, "", text, ""]
    path = os.path.join(ROOT, "data", "credits.txt")
    with open(path, "w", encoding="utf-8") as f:
        f.write("\n".join(out))
    print(f"{len(crates)} libraries, {len(texts)} licence texts, no text of their own: {', '.join(missing) or 'none'}")


main()
