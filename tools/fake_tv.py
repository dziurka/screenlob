#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""A pretend Cast TV for testing without one. Written from the protocol documents,
separately from the sender, so that a shared misunderstanding is less likely.

Prints one JSON line of measurements per second and can save the received video.
Capture-to-arrival times are true only if the sender runs on the same computer.
"""
import argparse, base64, collections, functools, hashlib, http.server, json, os, random, shlex, signal, socket, ssl
import struct, subprocess, tempfile, threading, time
from cryptography.hazmat.primitives.ciphers import Cipher, algorithms, modes

NTP_UNIX = 2208988800
APP = "0F5096E8"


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
        self.frames, self.done, self.next = {}, set(), 0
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


def media(sock, streams, args, stop):
    out = open(args.out, "wb") if args.out else None
    sock.settimeout(0.02)
    peer, last_fb, last_print = None, 0, time.time()
    began = last_print
    delayed = collections.deque()
    while not stop.is_set():
        try:
            sock.settimeout(0.001 if delayed else 0.02)
            data, peer = sock.recvfrom(2048)
        except socket.timeout:
            data = b""
        now = time.time()
        if args.lag or args.spike:
            if data:
                spike = args.spike if now % 2 < 0.05 else 0
                due = now + (args.lag + spike) / 1000
                delayed.append((max(due, delayed[-1][0] if delayed else 0), data))
            data = delayed.popleft()[1] if delayed and delayed[0][0] <= now else b""
        complete = False
        if args.stall_at and args.stall_at < now - began < args.stall_at + args.stall_for:
            continue  # as if the Wi-Fi went away
        if data and random.random() * 100 >= args.loss:
            if data[1] == 200:
                ssrc, sec, frac, rtp = struct.unpack(">IIII", data[4:20])
                for s in streams:
                    if s.tx == ssrc:
                        mid = (sec & 0xFFFF) << 16 | frac >> 16
                        s.sr = (sec - NTP_UNIX + frac / 2**32, rtp, mid, now)
            else:
                assert data[0] == 0x80, "bad RTP version"
                rtp, ssrc, flags, fid8, pid, last, ref8 = struct.unpack(">IIBBHHB", data[4:19])
                s = next(s for s in streams if s.tx == ssrc)
                assert bool(data[1] & 0x80) == (pid == last), "bad marker"
                payload = data[19:]
                if flags & 0x3F:
                    kind, new_delay = struct.unpack(">HH", payload[:4])
                    assert flags & 0x3F == 1 and kind == 1 << 10 | 2, "unknown extension"
                    payload = payload[4:]
                    s.delay = new_delay
                fid = s.next + ((fid8 - s.next) & 255)
                if fid - s.next < 128:
                    f = s.frames.setdefault(
                        fid, {"p": {}, "n": last + 1, "rtp": rtp, "key": flags >> 7, "ref": ref8})
                    whole = len(f["p"]) == f["n"]
                    f["p"][pid] = payload
                    if len(f["p"]) == f["n"] and not whole:
                        complete = True
                        if s.sr:
                            lag = now - s.wall(rtp)
                            s.arrival.append(lag * 1000)
                            late = max(0, round(lag * 1000 + args.decode - s.delay))
                            s.late += late > 0
                            s.shown.append((rtp, late))
                    while (f := s.frames.get(s.next)) and len(f["p"]) == f["n"]:
                        want = s.next if f["key"] else s.next - 1
                        assert f["ref"] == want & 255, "bad reference"
                        assert s.next or f["key"], "stream starts without a key frame"
                        clear = s.decrypt(s.next, b"".join(f["p"][i] for i in range(f["n"])))
                        if s.kind == "video_source" and out:
                            out.write(clear)
                        s.keys += f["key"]
                        s.bytes += len(clear)
                        s.total += 1
                        del s.frames[s.next]
                        s.next += 1
        if peer and (complete or now - last_fb > 0.02):
            last_fb = now
            for s in streams:
                if random.random() * 100 >= args.loss:
                    sock.sendto(s.feedback(), peer)
        if now - last_print >= 1:
            last_print = now
            for s in streams:
                a = sorted(s.arrival)
                print(json.dumps({
                    "stream": s.kind, "frames": len(a), "keys": s.keys, "kbit": s.bytes // 125,
                    "arrival_ms_p50": round(a[len(a) // 2], 1) if a else None,
                    "arrival_ms_p99": round(a[len(a) * 99 // 100], 1) if a else None,
                    "late": s.late, "delay": s.delay, "total": s.total}), flush=True)
                s.arrival, s.keys, s.bytes, s.late = [], 0, 0, 0


class Receiver:
    """Our own receiver app, with Google's real Cast library in a real browser. The library
    reaches the TV's own software over a WebSocket on port 8008, which this pretends to be."""
    SYSTEM = "urn:x-cast:com.google.cast.system"

    # A TV puts something of its own before the name that a sender gives itself.
    PREFIX = "0f3c-77.4:"

    def __init__(self, app, folder, browser, forward, starter=None, intruder=False, unnamed=False):
        self.unnamed = unnamed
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


def control(conn, args):
    receiver = None
    stop, workers, running, browser = threading.Event(), [], False, None
    buf = b""

    def status(rid):
        apps = [{"appId": running, "sessionId": "s1", "transportId": "t1"}] if running else []
        return {"type": "RECEIVER_STATUS", "requestId": rid, "status": {"applications": apps}}

    conn.sendall(encode("transport-0", "*", "urn:x-cast:com.google.cast.tp.heartbeat", {"type": "PING"}))
    try:
        while True:
            chunk = conn.recv(4096)
            if not chunk:
                break
            buf += chunk
            while len(buf) >= 4 and len(buf) >= 4 + (n := struct.unpack(">I", buf[:4])[0]):
                m, buf = decode(buf[4:4 + n]), buf[4 + n:]
                body = json.loads(m[6])
                kind = body.get("type", "a page to open" if "url" in body else "?")
                print("control:", kind, flush=True)
                if receiver and m[3] == "t1":
                    if kind == "CONNECT":
                        receiver.connect(m[2])
                    else:
                        receiver.message(m[2], m[4], m[6])
                    continue

                def reply(b, src=m[3], ns=m[4]):
                    conn.sendall(encode(src, m[2], ns, b))

                rid = body.get("requestId")
                if kind == "GET_APP_AVAILABILITY":
                    reply({"responseType": kind, "requestId": rid,
                           "availability": {a: "APP_UNAVAILABLE" if args.unoffered and a == args.receiver_id
                                            else "APP_AVAILABLE" for a in body["appId"]}})
                elif kind == "GET_STATUS":
                    reply(status(rid))
                elif kind == "LAUNCH":
                    if args.refuse == "SILENCE":
                        continue
                    if args.refuse:
                        reply({"type": "LAUNCH_ERROR", "requestId": rid, "reason": args.refuse})
                        continue
                    running = body["appId"]
                    reply(status(rid))
                    if running == args.receiver_id:
                        receiver = Receiver(running, args.receiver, args.browser, lambda to, ns, b: (
                            conn.sendall(encode("t1", to, ns, b))),
                            starter="somebody-else" if args.taken else None, intruder=args.intruder, unnamed=args.unnamed)
                        args.taken = False
                elif kind == "STOP":
                    running = False
                    if receiver:
                        receiver.close()
                        receiver = None
                    reply(status(rid))
                elif "url" in body:
                    # The new page takes the place of the app's own, which closes its connection.
                    assert running == "84912283" and body["force"] is True, body
                    reply({"type": "CLOSE"}, ns="urn:x-cast:com.google.cast.tp.connection")
                    print("page:", body["url"], flush=True)
                    if args.browser:
                        browser = subprocess.Popen([*shlex.split(args.browser), body["url"]],
                                                   start_new_session=True)
                elif kind == "OFFER":
                    offers = body["offer"]["supportedStreams"]
                    chosen = [next((o for o in offers if o["type"] == t), None)
                              for t in ("audio_source", "video_source")]
                    streams = [Stream(o, o["ssrc"] + 1) for o in chosen if o]
                    udp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
                    udp.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 1 << 21)
                    udp.bind(("127.0.0.1", 0))
                    w, h = args.max_size.split("x")
                    reply({"type": "ANSWER", "seqNum": body["seqNum"], "result": "ok", "answer": {
                        "udpPort": udp.getsockname()[1],
                        "sendIndexes": [o["index"] for o in chosen if o],
                        "ssrcs": [s.rx for s in streams],
                        "constraints": {"video": {"maxDimensions": {
                            "width": int(w), "height": int(h), "frameRate": "60"}}}}})
                    t = threading.Thread(target=media, args=(udp, streams, args, stop))
                    t.start()
                    workers.append(t)
    except (ConnectionError, ssl.SSLError) as e:
        print("control: connection lost", e, flush=True)
    stop.set()
    if receiver:
        receiver.close()
    if browser:
        os.killpg(browser.pid, signal.SIGTERM)
    for t in workers:
        t.join()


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
        control(ctx.wrap_socket(conn, server_side=True), args)
        if not args.again:
            break


main()
