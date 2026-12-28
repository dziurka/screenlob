#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""A pretend Cast TV for testing without one. Written from the protocol documents,
separately from the sender, so that a shared misunderstanding is less likely.

Prints one JSON line of measurements per second and can save the received video.
Capture-to-arrival times are true only if the sender runs on the same computer.
"""
import argparse
import base64
import collections
import functools
import hashlib
import http.server
import json
import os
import random
import shlex
import signal
import socket
import ssl
import struct
import subprocess
import tempfile
import threading
import time

from cryptography.hazmat.primitives.ciphers import Cipher, algorithms, modes

NTP_UNIX = 2208988800


def varint(n):
    out = b""
    while True:
        out += bytes([n & 127 | (128 if n > 127 else 0)])
        n >>= 7
        if not n:
            return out


def encode(src, dst, ns, body):
    out = b"\x08\x00"
    for tag, text in ((2, src), (3, dst), (4, ns)):
        out += bytes([tag << 3 | 2]) + varint(len(text.encode())) + text.encode()
    text = json.dumps(body).encode()
    out += b"\x28\x00\x32" + varint(len(text)) + text
    return struct.pack(">I", len(out)) + out


def decode(data):
    fields, i = {}, 0

    def read():
        nonlocal i
        n = shift = 0
        while True:
            b = data[i]
            i += 1
            n |= (b & 127) << shift
            shift += 7
            if b < 128:
                return n

    while i < len(data):
        tag = read()
        n = read()
        if tag & 7 == 2:
            fields[tag >> 3] = data[i:i + n].decode()
            i += n
        else:
            fields[tag >> 3] = n
    return fields


class Stream:
    def __init__(self, offer, ssrc):
        self.kind, self.tx, self.rx = offer["type"], offer["ssrc"], ssrc
        self.rate = int(offer["timeBase"].split("/")[1])
        self.key, self.iv = bytes.fromhex(offer["aesKey"]), bytes.fromhex(offer["aesIvMask"])
        self.delay = offer["targetDelay"]
        self.frames, self.next = {}, 0
        self.sr = None
        self.shown = []
        self.count = 0
        self.arrival, self.keys, self.bytes, self.late, self.total = [], 0, 0, 0, 0

    def wall(self, rtp):
        """Wall time a media timestamp stands for, from the latest sender report."""
        d = (rtp - self.sr[1] + (1 << 31)) % (1 << 32) - (1 << 31)
        return self.sr[0] + d / self.rate

    def decrypt(self, fid, data):
        nonce = bytes(8) + struct.pack(">I", fid) + bytes(4)
        nonce = bytes(a ^ b for a, b in zip(nonce, self.iv))
        return Cipher(algorithms.AES(self.key), modes.CTR(nonce)).decryptor().update(data)

    def take(self, data, now, decode_ms):
        """Keeps one packet. Returns whether it was the last one that its frame needed."""
        rtp, _, flags, fid8, pid, last, ref8 = struct.unpack(">IIBBHHB", data[4:19])
        assert bool(data[1] & 0x80) == (pid == last), "bad marker"
        payload = data[19:]
        if flags & 0x3F:
            kind, new_delay = struct.unpack(">HH", payload[:4])
            assert flags & 0x3F == 1 and kind == 1 << 10 | 2, "unknown extension"
            payload = payload[4:]
            self.delay = new_delay
        fid = self.next + ((fid8 - self.next) & 255)
        if fid - self.next >= 128:
            return False        # it is there already
        frame = self.frames.setdefault(
            fid, {"p": {}, "n": last + 1, "rtp": rtp, "key": flags >> 7, "ref": ref8})
        was_whole = len(frame["p"]) == frame["n"]
        frame["p"][pid] = payload
        if was_whole or len(frame["p"]) < frame["n"]:
            return False
        if self.sr:
            lag = (now - self.wall(rtp)) * 1000
            self.arrival.append(lag)
            late = max(0, round(lag + decode_ms - self.delay))
            self.late += late > 0
            self.shown.append((rtp, late))
        return True

    def decode(self):
        """The frames that can be shown now, in their order."""
        while (frame := self.frames.get(self.next)) and len(frame["p"]) == frame["n"]:
            wanted = self.next if frame["key"] else self.next - 1
            assert frame["ref"] == wanted & 255, "bad reference"
            assert self.next or frame["key"], "stream starts without a key frame"
            clear = self.decrypt(self.next, b"".join(frame["p"][i] for i in range(frame["n"])))
            self.keys += frame["key"]
            self.bytes += len(clear)
            self.total += 1
            del self.frames[self.next]
            self.next += 1
            yield clear

    def measurements(self):
        """Of the time since the last call."""
        a = sorted(self.arrival)
        told = {
            "stream": self.kind, "frames": len(a), "keys": self.keys, "kbit": self.bytes // 125,
            "arrival_ms_p50": round(a[len(a) // 2], 1) if a else None,
            "arrival_ms_p99": round(a[len(a) * 99 // 100], 1) if a else None,
            "late": self.late, "delay": self.delay, "total": self.total}
        self.arrival, self.keys, self.bytes, self.late = [], 0, 0, 0
        return told

    def feedback(self):
        cp = self.next - 1
        losses, acks = [], []
        newest = max(self.frames, default=cp)
        for fid in range(self.next, newest + 1):
            f = self.frames.get(fid)
            if f is None:
                losses.append((fid, 0xFFFF))
            elif len(f["p"]) == f["n"]:
                acks.append(fid)
            else:
                # Packets past the newest one seen are probably still on their way.
                top = f["n"] if fid < newest else max(f["p"]) + 1
                losses += [(fid, p) for p in range(top) if p not in f["p"]]
        losses = losses[:200]
        body = struct.pack(">II4sBBH", self.rx, self.tx, b"CAST", cp & 255, len(losses), self.delay)
        for fid, p in losses:
            body += struct.pack(">BHB", fid & 255, p, 0)
        bits = bytearray(2)
        for fid in acks:
            k = fid - cp - 2
            while k >= 0 and k // 8 >= len(bits):
                bits += bytes(4)
            if k >= 0:
                bits[k // 8] |= 1 << k % 8
        body += b"CST2" + bytes([self.count & 255, len(bits)]) + bytes(bits)
        self.count += 1
        out = struct.pack(">BBH", 0x8F, 206, len(body) // 4) + body
        rr = struct.pack(">I", self.rx)
        n = 0
        if self.sr:
            n = 1
            held = int((time.time() - self.sr[3]) * 65536)
            rr += struct.pack(">IIIIII", self.tx, 0, 0, 0, self.sr[2], held)
        log = b""
        for rtp, late in self.shown:
            log += struct.pack(">IIHH", rtp, 0, late, 12 << 12)
        self.shown = []
        if log:
            log = struct.pack(">I4s", self.rx, b"CAST") + log
            log = struct.pack(">BBH", 0x82, 204, len(log) // 4) + log
        return struct.pack(">BBH", 0x80 | n, 201, len(rr) // 4) + rr + out + log


class Media:
    """Takes the packets of the picture and the sound, and tells the sender what is missing."""

    def __init__(self, sock, streams, args, stop):
        self.sock, self.streams, self.args, self.stop = sock, streams, args, stop
        self.out = open(args.out, "wb") if args.out else None
        self.peer = None
        self.began = time.time()
        self.delayed = collections.deque()

    def run(self):
        last_feedback, last_print = 0, self.began
        while not self.stop.is_set():
            data = self.receive()
            now = time.time()
            if self.args.lag or self.args.spike:
                data = self.delay(data, now)
            if self.is_stalled(now):
                continue
            complete = bool(data) and not self.is_lost() and self.take(data, now)
            if self.peer and (complete or now - last_feedback > 0.02):
                last_feedback = now
                for stream in self.streams:
                    if not self.is_lost():
                        self.sock.sendto(stream.feedback(), self.peer)
            if now - last_print >= 1:
                last_print = now
                for stream in self.streams:
                    print(json.dumps(stream.measurements()), flush=True)

    def receive(self):
        self.sock.settimeout(0.001 if self.delayed else 0.02)
        try:
            data, self.peer = self.sock.recvfrom(2048)
            return data
        except socket.timeout:
            return b""

    def delay(self, data, now):
        """Holds packets back in their order. Returns the one that is due now, if any."""
        if data:
            spike = self.args.spike if now % 2 < 0.05 else 0
            due = now + (self.args.lag + spike) / 1000
            self.delayed.append((max(due, self.delayed[-1][0] if self.delayed else 0), data))
        return self.delayed.popleft()[1] if self.delayed and self.delayed[0][0] <= now else b""

    def is_stalled(self, now):
        """As if the Wi-Fi went away."""
        start = self.args.stall_at
        return bool(start) and start < now - self.began < start + self.args.stall_for

    def is_lost(self):
        return random.random() * 100 < self.args.loss

    def take(self, data, now):
        """Returns whether a frame is complete now."""
        if data[1] == 200:
            ssrc, sec, frac, rtp = struct.unpack(">IIII", data[4:20])
            for stream in self.streams:
                if stream.tx == ssrc:
                    middle = (sec & 0xFFFF) << 16 | frac >> 16
                    stream.sr = (sec - NTP_UNIX + frac / 2**32, rtp, middle, now)
            return False
        assert data[0] == 0x80, "bad RTP version"
        ssrc, = struct.unpack(">I", data[8:12])
        stream = next(s for s in self.streams if s.tx == ssrc)
        complete = stream.take(data, now, self.args.decode)
        for clear in stream.decode():
            if stream.kind == "video_source" and self.out:
                self.out.write(clear)
        return complete


class Receiver:
    """Our own receiver app, with Google's real Cast library in a real browser. The library
    reaches the TV's own software over a WebSocket on port 8008, which this pretends to be."""
    SYSTEM = "urn:x-cast:com.google.cast.system"

    MEDIA = "urn:x-cast:com.google.cast.media"

    # A TV puts something of its own before the name that a sender gives itself.
    PREFIX = "0f3c-77.4:"

    def __init__(self, app, folder, browser, forward, starter=None, intruder=False, unnamed=False):
        self.unnamed = unnamed
        self.media_session, self.last_said = 1, None
        self.starter, self.intruder = starter, intruder
        self.app, self.forward, self.senders, self.ws = app, forward, [], None
        self.lock = threading.Lock()
        self.pages = self.serve_pages(folder)
        self.bus = socket.create_server(("127.0.0.1", 8008))
        threading.Thread(target=self.run, daemon=True).start()
        url = f"https://localhost:{self.pages.server_address[1]}/index.html"
        self.browser = subprocess.Popen([*shlex.split(browser), url], start_new_session=True)

    @staticmethod
    def serve_pages(folder):
        handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=folder)
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
        server.socket = tls().wrap_socket(server.socket, server_side=True)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        return server

    def run(self):
        try:
            while True:
                conn, _ = self.bus.accept()
                head = b""
                while b"\r\n\r\n" not in head:
                    head += conn.recv(1)
                key = next(l.split(b":")[1].strip() for l in head.split(b"\r\n")
                           if l.lower().startswith(b"sec-websocket-key"))
                accept = base64.b64encode(hashlib.sha1(key + b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11").digest())
                conn.sendall(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n"
                             b"Connection: Upgrade\r\nSec-WebSocket-Accept: " + accept + b"\r\n\r\n")
                self.read(conn)
        except OSError:
            pass

    def read(self, conn):
        f, text = conn.makefile("rb"), b""
        while head := f.read(2):
            n = head[1] & 127
            if n > 125:
                n = int.from_bytes(f.read(2 if n == 126 else 8), "big")
            mask = f.read(4)
            data = bytes(b ^ mask[i % 4] for i, b in enumerate(f.read(n)))
            if head[0] & 15 == 8:
                return
            text += data
            if head[0] & 128:
                self.said(conn, json.loads(text))
                text = b""

    def said(self, conn, m):
        body = json.loads(m["data"]) if isinstance(m["data"], str) else m["data"]
        if m["namespace"] == self.MEDIA:
            return self.player_said(body)
        if m["namespace"] != self.SYSTEM:
            if m["senderId"] == "intruder":
                print("the intruder hears:", body, flush=True)
                return
            return self.forward(m["senderId"].removeprefix(self.PREFIX), m["namespace"], body)
        print("cast library:", body.get("type"), flush=True)
        if body.get("type") == "ready":
            with self.lock:
                self.ws = conn
            self.system({"type": "ready", "applicationId": self.app, "applicationName": "Screenlob",
                         "sessionId": "s1", "version": "1.68", **({} if self.unnamed else {"launchingSenderId": self.starter or self.PREFIX + self.senders[0]}),
                         "deviceCapabilities": {"display_supported": True}})
            for sender in self.senders:
                self.system({"type": "senderconnected", "senderId": self.PREFIX + sender, "userAgent": "fake"})
            if self.intruder:
                threading.Thread(target=self.intrude, daemon=True).start()

    def push(self, sender, namespace, data):
        payload = json.dumps({"namespace": namespace, "senderId": sender, "data": data}).encode()
        n = len(payload)
        head = bytes([129, n]) if n < 126 else b"\x81\x7e" + n.to_bytes(2, "big")
        with self.lock:
            if self.ws:
                self.ws.sendall(head + payload)

    def system(self, body):
        self.push("SystemSender", self.SYSTEM, json.dumps(body))

    def connect(self, sender):
        self.senders.append(sender)
        self.system({"type": "senderconnected", "senderId": self.PREFIX + sender, "userAgent": "fake"})

    def intrude(self):
        """Somebody else on the network, before and during the cast."""
        self.system({"type": "senderconnected", "senderId": "intruder", "userAgent": "fake"})
        for _ in range(200 if self.unnamed else 8):
            time.sleep(.02 if self.unnamed else .4)
            for secret in ("guess" * 8, "short", None):
                self.push("intruder", "urn:x-cast:io.github.dziurka.screenlob", json.dumps(
                    {"type": "start", "version": 1, "session": "x", "sender": "intruder", "secret": secret}))
            self.push("intruder", "urn:x-cast:io.github.dziurka.screenlob", json.dumps(
                {"type": "answer", "id": 1, "description": {"type": "answer", "sdp": "x"}}))

    def player_said(self, body):
        for status in body.get("status") or [] if body["type"] == "MEDIA_STATUS" else []:
            self.media_session = status.get("mediaSessionId", self.media_session)
        media = [s.get("media", {}).get("contentId") for s in body.get("status") or [] if isinstance(s, dict)]
        said = (body["type"], body.get("reason"), media, [s.get("playerState") for s in body.get("status") or [] if isinstance(s, dict)])
        if said != self.last_said:
            print("Google's player says:", *said, flush=True)
        self.last_said = said

    def tell_player(self, address):
        """Somebody else on the network wants Google's player to play this."""
        media = {"contentId": address, "contentUrl": address, "contentType": "video/mp4", "streamType": "BUFFERED"}
        item = {"media": media, "autoplay": True, "itemId": 7}
        new = {"media": media, "autoplay": True}
        self.system({"type": "senderconnected", "senderId": "stranger", "userAgent": "fake"})
        for i, body in enumerate((
                {"type": "LOAD", **new},
                {"type": "LOAD", "autoplay": True, "queueData": {"items": [new], "startIndex": 0}},
                {"type": "QUEUE_LOAD", "items": [new], "startIndex": 0, "repeatMode": "REPEAT_OFF"},
                {"type": "QUEUE_INSERT", "items": [new], "currentItemIndex": 0},
                {"type": "QUEUE_UPDATE", "items": [item], "currentItemId": 7},
                {"type": "QUEUE_UPDATE", "jump": 1},
                {"type": "PRELOAD", "itemId": 7, **new},
                {"type": "LOAD_BY_ENTITY", "entity": address},
                {"type": "RESUME_SESSION", "sessionState": {"loadRequestData": {"type": "LOAD", **new}}})):
            print("a stranger says", body["type"], flush=True)
            self.push("stranger", self.MEDIA, json.dumps(
                {"requestId": 900 + i, "sessionId": "s1", "mediaSessionId": self.media_session, **body}))
            time.sleep(1.5)

    def message(self, sender, namespace, text):
        # What comes before the page is ready is lost, as the sender should expect.
        self.push(self.PREFIX + sender, namespace, text)

    def close(self):
        with self.lock:
            self.ws = None
        os.killpg(self.browser.pid, signal.SIGTERM)
        self.browser.wait()
        # Closing alone leaves it open for as long as the other thread waits on it.
        self.bus.shutdown(socket.SHUT_RDWR)
        self.bus.close()
        self.pages.shutdown()


class Control:
    """The connection that a sender opens first. Serves one sender."""

    def __init__(self, conn, args):
        self.conn, self.args = conn, args
        self.running = None     # the ID of the app
        self.receiver = self.browser = None
        self.stop, self.workers = threading.Event(), []

    def run(self):
        self.send("transport-0", "*", "urn:x-cast:com.google.cast.tp.heartbeat", {"type": "PING"})
        try:
            for message in self.messages():
                self.hear(message)
        except (ConnectionError, ssl.SSLError) as e:
            print("control: connection lost", e, flush=True)
        self.stop.set()
        if self.receiver:
            self.receiver.close()
        if self.browser:
            os.killpg(self.browser.pid, signal.SIGTERM)
        for worker in self.workers:
            worker.join()

    def send(self, src, dst, namespace, body):
        self.conn.sendall(encode(src, dst, namespace, body))

    def messages(self):
        buf = b""
        while chunk := self.conn.recv(4096):
            buf += chunk
            while len(buf) >= 4 and len(buf) >= 4 + (n := struct.unpack(">I", buf[:4])[0]):
                message, buf = decode(buf[4:4 + n]), buf[4 + n:]
                yield message

    def hear(self, message):
        sender, target, namespace, text = (message[i] for i in (2, 3, 4, 6))
        body = json.loads(text)
        kind = body.get("type", "a page to open" if "url" in body else "?")
        print("control:", kind, flush=True)
        if self.receiver and target == "t1":
            if kind == "CONNECT":
                self.receiver.connect(sender)
            else:
                self.receiver.message(sender, namespace, text)
            return

        def reply(answer, namespace=namespace):
            self.send(target, sender, namespace, answer)

        rid = body.get("requestId")
        if kind == "GET_APP_AVAILABILITY":
            reply({"responseType": kind, "requestId": rid,
                   "availability": {app: self.availability(app) for app in body["appId"]}})
        elif kind == "GET_STATUS":
            reply(self.status(rid))
        elif kind == "SET_VOLUME":
            print("volume", body["volume"], flush=True)
            reply(self.status(rid))
        elif kind == "LAUNCH":
            self.launch(body["appId"], rid, reply)
        elif kind == "STOP":
            self.running = None
            if self.receiver:
                self.receiver.close()
                self.receiver = None
            reply(self.status(rid))
        elif "url" in body:
            # The new page takes the place of the app's own, which closes its connection.
            assert self.running == "84912283" and body["force"] is True, body
            reply({"type": "CLOSE"}, "urn:x-cast:com.google.cast.tp.connection")
            print("page:", body["url"], flush=True)
            if self.args.browser:
                self.browser = subprocess.Popen([*shlex.split(self.args.browser), body["url"]],
                                                start_new_session=True)
        elif kind == "OFFER":
            reply({"type": "ANSWER", "seqNum": body["seqNum"], "result": "ok",
                   "answer": self.answer(body["offer"]["supportedStreams"])})

    def availability(self, app):
        missing = self.args.unoffered and app == self.args.receiver_id
        return "APP_UNAVAILABLE" if missing else "APP_AVAILABLE"

    def status(self, rid):
        apps = [{"appId": self.running, "sessionId": "s1", "transportId": "t1"}] if self.running else []
        return {"type": "RECEIVER_STATUS", "requestId": rid, "status": {"applications": apps, "volume": {"level": .2, "muted": False}}}

    def launch(self, app, rid, reply):
        args = self.args
        refuse = args.refuse if args.refuse_only in (None, app) else None
        print("asked for", app, refuse or "", flush=True)
        if refuse:
            if refuse != "SILENCE":
                reply({"type": "LAUNCH_ERROR", "requestId": rid, "reason": refuse})
            return
        self.running = app
        reply(self.status(rid))
        if app == args.receiver_id:
            self.receiver = Receiver(
                app, args.receiver, args.browser,
                lambda to, namespace, body: self.send("t1", to, namespace, body),
                starter="somebody-else" if args.taken else None,
                intruder=args.intruder, unnamed=args.unnamed)
            args.taken = False

    def answer(self, offers):
        """Takes the first stream of each kind, and starts to receive them."""
        firsts = (next((o for o in offers if o["type"] == kind), None)
                  for kind in ("audio_source", "video_source"))
        chosen = [offer for offer in firsts if offer]
        streams = [Stream(offer, offer["ssrc"] + 1) for offer in chosen]
        udp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        udp.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 1 << 21)
        udp.bind((self.args.address, 0))
        worker = threading.Thread(target=Media(udp, streams, self.args, self.stop).run)
        worker.start()
        self.workers.append(worker)
        width, height = self.args.max_size.split("x")
        return {
            "udpPort": udp.getsockname()[1],
            "sendIndexes": [offer["index"] for offer in chosen],
            "ssrcs": [stream.rx for stream in streams],
            "constraints": {"video": {"maxDimensions": {
                "width": int(width), "height": int(height), "frameRate": "60"}}}}


@functools.cache
def tls():
    with tempfile.TemporaryDirectory() as d:
        cert, key = os.path.join(d, "c"), os.path.join(d, "k")
        subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=fake",
                        "-keyout", key, "-out", cert, "-days", "1"], check=True, capture_output=True)
        ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        ctx.load_cert_chain(cert, key)
        return ctx


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--port", type=int, default=18009)
    p.add_argument("--address", default="127.0.0.1", help="listen here")
    p.add_argument("--browser", help="command that opens the web page we are told to")
    p.add_argument("--receiver", help="folder with our receiver page; --browser has to take its certificate")
    p.add_argument("--receiver-id", default="SCRNLOB1", help="the ID of our receiver app")
    p.add_argument("--taken", action="store_true", help="the first time, our page belongs to somebody else")
    p.add_argument("--intruder", action="store_true", help="somebody else tries to take over our page")
    p.add_argument("--unnamed", action="store_true", help="do not tell our page who started it")
    p.add_argument("--refuse", help="start no app, for this reason, such as NOT_FOUND, or SILENCE to say nothing")
    p.add_argument("--refuse-only", metavar="ID", help="refuse only this app")
    p.add_argument("--unoffered", action="store_true", help="say that our receiver app is not available")
    p.add_argument("--again", action="store_true", help="take another sender after the first")
    p.add_argument("--loss", type=float, default=0, help="percent of packets to lose, each way")
    p.add_argument("--lag", type=float, default=0, help="ms every packet takes")
    p.add_argument("--spike", type=float, default=0, help="extra ms, for 50 ms every 2 s")
    p.add_argument("--decode", type=float, default=30, help="ms from arrival to picture")
    p.add_argument("--stall-at", type=float, help="drop all packets from this second on")
    p.add_argument("--stall-for", type=float, default=1, help="for this many seconds")
    p.add_argument("--max-size", default="1920x1080")
    p.add_argument("--out", help="save the received video here")
    args = p.parse_args()
    ctx = tls()
    server = socket.create_server((args.address, args.port))
    print("ready", flush=True)
    while True:
        conn, _ = server.accept()
        Control(ctx.wrap_socket(conn, server_side=True), args).run()
        if not args.again:
            break


main()
