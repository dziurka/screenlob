#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""A pretend Moonlight client for testing without a TV. Follows moonlight-common-c, and is
written separately from the host, so that a shared misunderstanding is less likely.

Pairs, starts a stream, drops some packets on purpose, repairs what it can with the parity
packets, saves the video, and prints JSON lines. Capture-to-arrival times are not known.
"""
import argparse, collections, hashlib, json, os, random, re, socket, ssl, struct, tempfile, time
import datetime
from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import padding, rsa
from cryptography.hazmat.primitives.ciphers import Cipher, algorithms, modes
from cryptography.hazmat.primitives.ciphers.aead import AESGCM

a = argparse.ArgumentParser()
a.add_argument("--host", default="127.0.0.1")
a.add_argument("--state", required=True, help="folder for our certificate")
a.add_argument("--pin", default="1234", help="written to --pin-to when the host asks")
a.add_argument("--pin-to", help="file or pipe that feeds the host's terminal")
a.add_argument("--size", default="1920x1080x60")
a.add_argument("--kbps", type=int, default=20000)
a.add_argument("--loss", type=float, default=0, help="percent of video packets to drop")
a.add_argument("--seconds", type=float, default=10)
a.add_argument("--leave", choices=["disconnect", "cancel", "vanish"], default="disconnect")
a.add_argument("--out")
o = a.parse_args()
W, H, FPS = map(int, o.size.split("x"))
PACKET = 1392


def say(**what):
    print(json.dumps(what), flush=True)


# Our certificate.
key_file, cert_file = os.path.join(o.state, "key.pem"), os.path.join(o.state, "cert.pem")
if not os.path.exists(cert_file):
    os.makedirs(o.state, exist_ok=True)
    key = rsa.generate_private_key(65537, 2048)
    name = x509.Name([x509.NameAttribute(x509.NameOID.COMMON_NAME, "NVIDIA GameStream Client")])
    now = datetime.datetime.now(datetime.timezone.utc)
    cert = (x509.CertificateBuilder().subject_name(name).issuer_name(name)
            .public_key(key.public_key()).serial_number(1).not_valid_before(now)
            .not_valid_after(now + datetime.timedelta(days=7000)).sign(key, hashes.SHA256()))
    open(key_file, "wb").write(key.private_bytes(serialization.Encoding.PEM,
        serialization.PrivateFormat.PKCS8, serialization.NoEncryption()))
    open(cert_file, "wb").write(cert.public_bytes(serialization.Encoding.PEM))
key = serialization.load_pem_private_key(open(key_file, "rb").read(), None)
pem = open(cert_file, "rb").read()
cert = x509.load_pem_x509_certificate(pem)
pinned = os.path.join(o.state, "host.pem")


def get(path, https=False, certificate=True, **query):
    query = {"uniqueid": "0123456789ABCDEF", "uuid": os.urandom(16).hex(), **query}
    s = socket.create_connection((o.host, 47984 if https else 47989), 130)
    if https:
        # Like Moonlight: trust only the certificate seen while pairing.
        c = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
        c.check_hostname, c.verify_mode = False, ssl.CERT_NONE
        if certificate:
            c.load_cert_chain(cert_file, key_file)
        s = c.wrap_socket(s)
        host = x509.load_pem_x509_certificate(open(pinned, "rb").read())
        assert s.getpeercert(True) == host.public_bytes(serialization.Encoding.DER), "other host"
    q = "&".join(f"{k}={v}" for k, v in query.items())
    s.sendall(f"GET {path}?{q} HTTP/1.1\r\nHost: {o.host}\r\n\r\n".encode())
    data = b""
    while chunk := s.recv(65536):
        data += chunk
    head, body = data.split(b"\r\n\r\n", 1)
    assert head.startswith(b"HTTP/1.1 200"), head
    return body.decode()


def field(xml, name):
    found = re.search(f"<{name}>([^<]*)</{name}>", xml)
    return found and found[1]


def pair():
    salt = os.urandom(16)
    aes = Cipher(algorithms.AES(hashlib.sha256(salt + o.pin.encode()).digest()[:16]), modes.ECB())
    enc = lambda d: aes.encryptor().update(d)
    dec = lambda d: aes.decryptor().update(d)
    import threading
    def type_pin():
        time.sleep(1)
        with open(o.pin_to, "w") as f:
            f.write(o.pin + "\n")
    threading.Thread(target=type_pin, daemon=True).start()
    answer = get("/pair", devicename="roth", updateState=1, phrase="getservercert",
                 salt=salt.hex(), clientcert=pem.hex())
    assert field(answer, "paired") == "1", answer
    host_pem = bytes.fromhex(field(answer, "plaincert"))
    host = x509.load_pem_x509_certificate(host_pem)
    challenge = os.urandom(16)
    answer = get("/pair", updateState=1, clientchallenge=enc(challenge).hex())
    answer = dec(bytes.fromhex(field(answer, "challengeresponse")))
    host_hash, host_challenge = answer[:32], answer[32:48]
    secret = os.urandom(16)
    mine = hashlib.sha256(host_challenge + cert.signature + secret).digest()
    answer = get("/pair", updateState=1, serverchallengeresp=enc(mine).hex())
    proof = bytes.fromhex(field(answer, "pairingsecret"))
    host.public_key().verify(proof[16:], proof[:16], padding.PKCS1v15(), hashes.SHA256())
    assert hashlib.sha256(challenge + host.signature + proof[:16]).digest() == host_hash, "PIN"
    signed = secret + key.sign(secret, padding.PKCS1v15(), hashes.SHA256())
    answer = get("/pair", updateState=1, clientpairingsecret=signed.hex())
    assert field(answer, "paired") == "1", answer
    open(pinned, "wb").write(host_pem)
    answer = get("/pair", https=True, updateState=1, phrase="pairchallenge")
    assert field(answer, "paired") == "1", answer
    say(paired=True)


# ENet, just enough of it.
class Enet:
    def __init__(self, port):
        self.s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.s.connect((o.host, port))
        self.s.setblocking(False)
        self.start, self.peer, self.session = time.time(), 0xFFF, 0
        self.sequence, self.unacked, self.seen = collections.Counter(), {}, set()
        self.connected = self.closed = False
        self.inbox, self.resent = [], 0
        self.command(2, 0xFF, struct.pack(">HBBIIIIIIIIII", 0, 0xFF, 0xFF, 900, 65536, 0x30,
                                          0, 0, 5000, 2, 2, random.getrandbits(32), 0))

    def now(self):
        return int((time.time() - self.start) * 1000) & 0xFFFF

    def transmit(self, command):
        head = 0x8000 | self.session << 12 | self.peer
        self.s.send(struct.pack(">HH", head, self.now()) + command)

    def command(self, kind, channel, rest):
        self.sequence[channel] += 1
        n = self.sequence[channel]
        command = struct.pack(">BBH", 0x80 | kind, channel, n) + rest
        self.unacked[channel, n] = [time.time(), command]
        self.transmit(command)

    def send(self, channel, data):
        self.command(6, channel, struct.pack(">H", len(data)) + data)

    def service(self):
        for entry in self.unacked.values():
            if time.time() - entry[0] > .5:
                entry[0] = time.time()
                self.resent += 1
                self.transmit(entry[1])
        while True:
            try:
                data = self.s.recv(4096)
            except BlockingIOError:
                return
            head, = struct.unpack_from(">H", data)
            assert not head & 0x4000, "compressed"
            sent, i = 0, 2
            if head & 0x8000:
                sent, i = struct.unpack_from(">H", data, 2)[0], 4
            while i < len(data):
                kind, channel, n = struct.unpack_from(">BBH", data, i)
                size = {1: 8, 2: 48, 3: 44, 4: 8, 5: 4, 6: 6, 7: 8, 8: 24, 9: 8, 10: 12, 11: 16,
                        12: 24}[kind & 15]
                body = data[i + 4:i + size]
                i += size
                if kind & 15 in (6, 7, 9):
                    n_bytes, = struct.unpack(">H", body[-2:])
                    body, i = data[i:i + n_bytes], i + n_bytes
                if kind & 15 == 3:
                    self.peer, self.session = struct.unpack_from(">HB", body)[0], body[3]
                    self.connected = True
                    self.unacked.pop((0xFF, 1), None)  # This is the answer to it.
                if kind & 0x80:
                    self.transmit(struct.pack(">BBHHH", 1, channel, n, n, sent))
                    if (channel, n) in self.seen:
                        continue
                    self.seen.add((channel, n))
                if kind & 15 == 1:
                    self.unacked.pop((channel, struct.unpack_from(">H", body)[0]), None)
                elif kind & 15 == 4:
                    self.closed = True
                elif kind & 15 == 6:
                    self.inbox.append(body)


class Control(Enet):
    def __init__(self, port, aes):
        super().__init__(port)
        self.aes, self.n = AESGCM(aes), 0

    def message(self, kind, body, channel=0):
        nonce = struct.pack("<I", self.n) + bytes(6) + b"CC"
        sealed = self.aes.encrypt(nonce, struct.pack("<HH", kind, len(body)) + body, None)
        self.send(channel, struct.pack("<HHI", 1, len(sealed) + 4, self.n)
                  + sealed[-16:] + sealed[:-16])
        self.n += 1

    def messages(self):
        got, self.inbox = self.inbox, []
        for m in got:
            kind, length, n = struct.unpack_from("<HHI", m)
            assert kind == 1 and length == len(m) - 4, m
            nonce = struct.pack("<I", n) + bytes(6) + b"HC"
            plain = self.aes.decrypt(nonce, m[24:] + m[8:24], None)
            yield struct.unpack_from("<H", plain)[0], plain[4:]


# Reed-Solomon with the matrix of nanors.
EXP, LOG = [0] * 512, [0] * 256
x = 1
for i in range(255):
    EXP[i] = EXP[i + 255] = x
    LOG[x] = i
    x = x << 1 ^ (0x11D if x > 127 else 0)
inverse = lambda v: EXP[255 - LOG[v]] if v else 0
TABLE = [bytes(EXP[LOG[c] + LOG[v]] if c and v else 0 for v in range(256)) for c in range(256)]


def add(p, q):
    return (int.from_bytes(p) ^ int.from_bytes(q)).to_bytes(len(p))


def repair(shards, count, spare):
    """Fills in the data shards that are None."""
    lost = [i for i in range(count) if shards[i] is None]
    rows = [j for j in range(spare) if shards[count + j] is not None][:len(lost)]
    if len(rows) < len(lost):
        return False
    m = lambda j, i: inverse((spare + i) ^ j)
    system = []
    for j in rows:
        right = shards[count + j]
        for i in range(count):
            if shards[i] is not None:
                right = add(right, shards[i].translate(TABLE[m(j, i)]))
        system.append(([m(j, i) for i in lost], right))
    for c in range(len(lost)):
        p = next(r for r in range(c, len(lost)) if system[r][0][c])
        system[c], system[p] = system[p], system[c]
        f = TABLE[inverse(system[c][0][c])]
        system[c] = ([f[v] for v in system[c][0]], system[c][1].translate(f))
        for r in range(len(lost)):
            if r != c and (g := system[r][0][c]):
                t = TABLE[g]
                system[r] = ([v ^ t[w] for v, w in zip(system[r][0], system[c][0])],
                             add(system[r][1], system[c][1].translate(t)))
    for i, (_, data) in zip(lost, system):
        shards[i] = data
    return True


def rtsp(method, target, body="", **headers):
    global cseq
    cseq += 1
    s = socket.create_connection((o.host, 48010), 5)
    lines = [f"{method} {target} RTSP/1.0", f"CSeq: {cseq}", "X-GS-ClientVersion: 14"]
    lines += [f"{k.replace('_', '-')}: {v}" for k, v in headers.items()]
    if body:
        lines += ["Content-type: application/sdp", f"Content-length: {len(body)}"]
    s.sendall(("\r\n".join(lines) + "\r\n\r\n" + body).encode())
    data = b""
    while chunk := s.recv(65536):
        data += chunk
    assert data.startswith(b"RTSP/1.0 200 OK"), data
    return data.decode()


info = get("/serverinfo")
say(host=field(info, "hostname"), paired_before=os.path.exists(pinned))
if not os.path.exists(pinned):
    pair()
assert field(get("/serverinfo", https=True), "PairStatus") == "1"
assert "not paired" in get("/applist", https=True, certificate=False), "strangers get in"
assert "not paired" in get("/launch", rikey="00" * 16), "strangers get in"
app = field(get("/applist", https=True), "ID")
aes = os.urandom(16)
answer = get("/launch", https=True, appid=app, mode=o.size, additionalStates=1, sops=0,
             rikey=aes.hex(), rikeyid=1, localAudioPlayMode=0, surroundAudioInfo=196610)
assert field(answer, "gamesession") == "1", answer
url, cseq = field(answer, "sessionUrl0"), 0
rtsp("OPTIONS", url)
assert "surround-params" in rtsp("DESCRIBE", url, Accept="application/sdp")
port = lambda text: int(re.search(r"server_port=(\d+)", text)[1])
rtsp("SETUP", "streamid=audio/0/0", Transport="unicast;X-GS-ClientPort=50000-50001")
video_port = port(rtsp("SETUP", "streamid=video/0/0", Transport="unicast"))
control_port = port(rtsp("SETUP", "streamid=control/13/0", Transport="unicast"))
sdp = "v=0\r\no=android 0 14 IN IPv4 0.0.0.0\r\ns=NVIDIA Streaming Client\r\n" + "".join(
    f"a={k}:{v} \r\n" for k, v in {
        "x-nv-video[0].clientViewportWd": W, "x-nv-video[0].clientViewportHt": H,
        "x-nv-video[0].maxFPS": FPS, "x-nv-video[0].packetSize": PACKET,
        "x-ml-video.configuredBitrateKbps": o.kbps,
        "x-nv-vqos[0].fec.minRequiredFecPackets": 2}.items())
rtsp("ANNOUNCE", "streamid=control/13/0", sdp, Session="Screenlob")
rtsp("PLAY", "/", Session="Screenlob")
say(agreed=True)

control = Control(control_port, aes)
video = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
video.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 4 << 20)
video.connect((o.host, video_port))
video.setblocking(False)
out = open(o.out, "wb") if o.out else None
began, started, first, pinged, reported = time.time(), False, None, 0, time.time()
blocks, count = {}, collections.Counter()
done, need_key, asked, frame_parts, total, sizes = 0, True, 0, {}, collections.Counter(), []
spans, last_sequence = [], None


def block_ready(frame, n, blocks_in_frame, block):
    """Puts a frame together once all of its blocks are here."""
    global done, need_key
    parts = frame_parts.setdefault(frame, {})
    data, spare = block["count"], block["spare"]
    shards = [block["packets"].get(i) for i in range(data + spare)]
    missing = shards[:data].count(None)
    if missing:
        assert repair(shards, data, spare)
        count["repaired"] += missing
        for i in range(data):
            flags = shards[i][24]
            wanted = 1 | (4 if i == 0 else 0) | (2 if i == data - 1 else 0)
            assert flags == wanted, f"repaired packet {i} has flags {flags}"
    parts[n] = b"".join(s[32:] for s in shards[:data])
    if len(parts) < blocks_in_frame:
        return
    whole = b"".join(parts[i] for i in range(blocks_in_frame))
    frame_parts.clear()
    assert whole[0] == 1, whole[:8]
    last, = struct.unpack_from("<H", whole, 4)
    whole = whole[8:len(whole) - (PACKET - 16) + last]
    is_key = whole.startswith(b"\0\0\0\1\x67") or whole.startswith(b"\0\0\0\1\x09")
    if done and frame != done + 1:
        count["lost_frames"] += frame - done - 1
        need_key = True
    done = frame
    if whole and header_key[frame]:
        need_key = False
        count["key"] += 1
    if need_key:
        count["unusable"] += 1
        return
    count["frames"] += 1
    count["bytes"] += len(whole)
    spans.append(time.time() - first_packet.get(frame, time.time()))
    if out:
        out.write(whole)


header_key, first_packet = collections.defaultdict(bool), {}
while time.time() - began < o.seconds and not control.closed:
    now = time.time()
    control.service()
    if control.connected and not started:
        started = True
        control.message(0x0305, bytes(2))
        control.message(0x0307, bytes(1))
    for kind, body in control.messages():
        say(message=hex(kind), body=body.hex())
    if now - pinged > .5:
        pinged = now
        video.send(b"PING" + bytes(16))
    if started and need_key and done and now - asked > .3:
        asked = now
        control.message(0x0302, bytes(2), 1)
        count["asked_for_key"] += 1
    if now - reported >= 1:
        reported = now
        total.update(count)
        spans.sort()
        say(**{**count, "kbps": count.pop("bytes", 0) * 8 // 1000,
               "frame_ms_p99": round(spans[len(spans) * 99 // 100] * 1000, 1) if spans else None})
        count.clear()
        spans.clear()
    try:
        packet = video.recv(2048)
    except BlockingIOError:
        time.sleep(.0005)
        continue
    first = first or now
    assert len(packet) == PACKET + 16 and packet[0] == 0x90, packet[:32]
    sequence, = struct.unpack_from(">H", packet, 2)
    assert last_sequence is None or sequence == (last_sequence + 1) & 0xFFFF, "sequence jump"
    last_sequence = sequence
    if random.random() * 100 < o.loss:
        count["dropped"] += 1
        continue
    frame, = struct.unpack_from("<I", packet, 20)
    fec, = struct.unpack_from("<I", packet, 28)
    index, data, percent = fec >> 12 & 0x3FF, fec >> 22, fec >> 4 & 0xFF
    n, blocks_in_frame = packet[27] >> 4 & 3, (packet[27] >> 6) + 1
    if frame <= done:
        continue
    first_packet.setdefault(frame, now)
    if n == 0 and index == 0:
        header_key[frame] = packet[35] == 2
    block = blocks.setdefault((frame, n), {"count": data, "spare": (data * percent + 99) // 100,
                                           "packets": {}, "ready": False})
    block["packets"][index] = packet
    if not block["ready"] and len(block["packets"]) >= data:
        block["ready"] = True
        if n == 0 and 0 not in block["packets"]:
            shards = [block["packets"].get(i) for i in range(data + block["spare"])]
            repair(shards, data, block["spare"])
            header_key[frame] = shards[0][35] == 2
        block_ready(frame, n, blocks_in_frame, block)
        for old in [k for k in blocks if k[0] < frame - 2]:
            del blocks[old]

total.update(count)
say(total=dict(total), first_picture_ms=first and round((first - began) * 1000),
    closed_by_host=control.closed, control_resent=control.resent)
if o.leave == "cancel":
    get("/cancel", https=True)
    end = time.time() + 2
    while time.time() < end and not control.closed:
        control.service()
        for kind, body in control.messages():
            say(message=hex(kind), body=body.hex())
        time.sleep(.01)
    say(closed_by_host=control.closed)
elif o.leave == "disconnect":
    control.command(4, 0xFF, bytes(4))
    time.sleep(.2)
if out:
    out.close()
