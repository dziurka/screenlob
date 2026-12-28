#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
# Parts: Copyright (C) 2026 The RustPlay contributors
"""A pretend AirPlay TV for testing without one: pairing with a PIN, the encrypted control
and event channels, clock questions over UDP, and the picture.

Prints one JSON line of measurements per second and can save the received video. It checks
every signature, counter and tag, so a wrong message ends the test.
"""
import argparse, hashlib, json, os, plistlib, socket, struct, threading, time, wave

from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey, Ed25519PublicKey
from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey, X25519PublicKey
from cryptography.hazmat.primitives.ciphers.aead import ChaCha20Poly1305
from cryptography.hazmat.primitives.kdf.hkdf import HKDF

N = int("FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74020BBEA63B139B22514A08798E3404DDEF9519B3CD3A431B302B0A6DF25F14374FE1356D6D51C245E485B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7EDEE386BFB5A899FA5AE9F24117C4B1FE649286651ECE45B3DC2007CB8A163BF0598DA48361C55D39A69163FA8FD24CF5F83655D23DCA3AD961C62F356208552BB9ED529077096966D670C354E4ABC9804F1746C08CA18217C32905E462E36CE3BE39E772C180E86039B2783A2EC07A28FB5C55DF06F4C52C9DE2BCBF6955817183995497CEA956AE515D2261898FA051015728E5A8AAAC42DAD33170D04507A33A85521ABDF1CBA64ECFB850458DBEF0A8AEA71575D060C7DB3970F85A6E1E4C7ABF5AE8CDB0933D71E8C94E04A25619DCEE3D2261AD2EE6BF12FFA06D98A0864D87602733EC86A64521F2B18177B200CBBE117577A615D6C770988C0BAD946E208E24FA074E5AB3143DB5BFCE0FD108E4B82D120A93AD2CAFFFFFFFFFFFFFFFF", 16)
G = 5
RAW = serialization.Encoding.Raw, serialization.PublicFormat.Raw


def big(n, size=None):
    return n.to_bytes(size or (n.bit_length() + 7) // 8, "big")


def sha(*parts):
    return hashlib.sha512(b"".join(parts)).digest()


def number(*parts):
    return int.from_bytes(sha(*parts), "big")


def hkdf(secret, salt, info):
    return HKDF(hashes.SHA512(), 32, salt.encode(), info.encode()).derive(secret)


def tlv(items):
    out = b""
    for tag, value in items:
        for i in range(0, max(len(value), 1), 255):
            part = value[i:i + 255]
            out += bytes([tag, len(part)]) + part
    return out


def untlv(data):
    out, i = {}, 0
    while i < len(data):
        tag, size = data[i], data[i + 1]
        out[tag] = out.get(tag, b"") + data[i + 2:i + 2 + size]
        i += 2 + size
    return out


def nonce(n):
    return bytes(4) + (n if isinstance(n, bytes) else struct.pack("<Q", n))


def say(**what):
    print(json.dumps(what), flush=True)


def exactly(sock, size):
    out = b""
    while len(out) < size:
        part = sock.recv(size - len(out))
        if not part:
            raise EOFError
        out += part
    return out


class Channel:
    """One side of a connection, plain until it gets keys."""

    def __init__(self, sock):
        self.sock, self.keys, self.buffer = sock, None, b""

    def encrypt(self, read, write):
        self.keys, self.count = (ChaCha20Poly1305(read), ChaCha20Poly1305(write)), [0, 0]

    def send(self, data):
        if self.keys:
            out = b""
            for i in range(0, len(data), 1024):
                part = data[i:i + 1024]
                size = struct.pack("<H", len(part))
                out += size + self.keys[1].encrypt(nonce(self.count[1]), part, size)
                self.count[1] += 1
            data = out
        self.sock.sendall(data)

    def fill(self):
        if self.keys:
            size = exactly(self.sock, 2)
            sealed = exactly(self.sock, struct.unpack("<H", size)[0] + 16)
            self.buffer += self.keys[0].decrypt(nonce(self.count[0]), sealed, size)
            self.count[0] += 1
        else:
            part = self.sock.recv(65536)
            if not part:
                raise EOFError
            self.buffer += part

    def message(self):
        while b"\r\n\r\n" not in self.buffer:
            self.fill()
        head, self.buffer = self.buffer.split(b"\r\n\r\n", 1)
        first, *lines = head.decode().split("\r\n")
        headers = {k.lower(): v.strip() for k, v in (l.split(":", 1) for l in lines)}
        size = int(headers.get("content-length", 0))
        while len(self.buffer) < size:
            self.fill()
        body, self.buffer = self.buffer[:size], self.buffer[size:]
        return first.split(), headers, body


class Refuse(Exception):
    """Answers with this status instead of OK."""


class Tv:
    def __init__(self, args):
        self.args = args
        self.key = Ed25519PrivateKey.from_private_bytes(
            hashlib.sha256(args.identity.encode()).digest()
        ) if args.identity else Ed25519PrivateKey.generate()
        self.public = self.key.public_key().public_bytes(*RAW)
        self.id = b"AA:BB:CC:DD:EE:FF"
        self.known = {}
        if args.known and os.path.exists(args.known):
            self.known = {bytes.fromhex(k): bytes.fromhex(v) for k, v in json.load(open(args.known)).items()}
        self.sessions = 0

    def serve(self):
        server = socket.create_server((self.args.address, self.args.port))
        say(event="listening", port=self.args.port, pin=self.args.pin)
        while True:
            sock, peer = server.accept()
            threading.Thread(target=self.client, args=(sock, peer[0]), daemon=True).start()

    def client(self, sock, peer):
        try:
            Client(self, sock, peer).run()
        except (EOFError, ConnectionError, OSError):
            say(event="client left")
        except Exception as e:
            say(event="ERROR", what=repr(e))
            sock.close()


class Client:
    def __init__(self, tv, sock, peer):
        self.tv, self.args, self.peer = tv, tv.args, peer
        self.channel, self.shared, self.srp = Channel(sock), None, {}
        self.open, self.pictures, self.sounds = [sock], 0, 0
        self.offset, self.asked = None, threading.Event()

    def run(self):
        try:
            while True:
                (method, path, _), headers, body = self.channel.message()
                keys = None
                if path in ("/pair-setup", "/pair-verify", "/pair-pin-start"):
                    assert headers["x-apple-hkp"] == "3"
                    if self.args.apple:
                        assert headers["x-apple-client-name"] and len(headers["x-apple-client-id"]) == 36
                        assert ("x-apple-pd" in headers) == (path == "/pair-verify")
                status = "200 OK"
                if path == "/pair-pin-start":
                    say(event="showing the PIN", pin=self.args.pin)
                    answer = b""
                    if self.args.apple:
                        status = "453 Not Enough Bandwidth"
                elif path == "/pair-setup":
                    answer = self.pair_setup(untlv(body))
                elif path == "/pair-verify":
                    answer, keys = self.pair_verify(untlv(body))
                elif path == "/info":
                    answer = plistlib.dumps({"deviceID": self.tv.id.decode(), "name": "Fake", **self.about()}, fmt=plistlib.FMT_BINARY)
                elif self.channel.keys is None:
                    raise ValueError(f"{method} without pairing")
                elif method == "SETUP":
                    try:
                        answer = self.setup(plistlib.loads(body), path)
                    except Refuse as e:
                        say(event="refused", status=str(e))
                        status, answer = str(e), b""
                elif method in ("RECORD", "TEARDOWN") or path == "/feedback":
                    if path != "/feedback":
                        say(event=method)
                    if method == "RECORD" and self.args.apple:
                        assert self.pictures == 1, "too early"
                    answer = b""
                else:
                    raise ValueError(f"unknown request {method} {path}")
                head = f"RTSP/1.0 {status}\r\nCSeq: {headers['cseq']}\r\nContent-Length: {len(answer)}\r\n\r\n"
                self.channel.send(head.encode() + answer)
                if keys:
                    self.channel.encrypt(*keys)
                if method == "TEARDOWN":
                    return
        finally:
            for sock in self.open:
                try:
                    sock.shutdown(socket.SHUT_RDWR)
                except OSError:
                    pass
                sock.close()

    def about(self):
        if not self.args.apple:
            return {"model": "S90F"}
        bits = [7, 14] if self.args.apple == "old" else [7, 14, 38, 43, 46, 48, 59]
        return {"model": "AppleTV14,1", "sourceVersion": "870.14.1", "features": sum(1 << b for b in bits), "statusFlags": 0x44}

    def pair_setup(self, ask):
        s = self.srp
        if ask[6] == b"\1":
            s["salt"], s["b"] = os.urandom(16), int.from_bytes(os.urandom(32), "big")
            x = number(s["salt"], sha(b"Pair-Setup:", self.args.pin.encode()))
            s["v"] = pow(G, x, N)
            s["B"] = (number(big(N), big(G, 384)) * s["v"] + pow(G, s["b"], N)) % N
            return tlv([(6, b"\2"), (2, s["salt"]), (3, big(s["B"]))])
        if ask[6] == b"\3":
            a = int.from_bytes(ask[3], "big")
            u = number(big(a, 384), big(s["B"], 384))
            s["key"] = sha(big(pow(a * pow(s["v"], u, N), s["b"], N)))
            group = bytes(p ^ q for p, q in zip(sha(big(N)), sha(big(G))))
            proof = sha(group, sha(b"Pair-Setup"), s["salt"], big(a), big(s["B"]), s["key"])
            if proof != ask[4]:
                say(event="wrong PIN")
                return tlv([(6, b"\4"), (7, b"\2")])
            return tlv([(6, b"\4"), (4, sha(big(a), proof, s["key"]))])
        assert ask[6] == b"\5"
        box = ChaCha20Poly1305(hkdf(s["key"], "Pair-Setup-Encrypt-Salt", "Pair-Setup-Encrypt-Info"))
        them = untlv(box.decrypt(nonce(b"PS-Msg05"), ask[5], None))
        signed = hkdf(s["key"], "Pair-Setup-Controller-Sign-Salt", "Pair-Setup-Controller-Sign-Info") + them[1] + them[3]
        Ed25519PublicKey.from_public_bytes(them[3]).verify(them[10], signed)
        self.tv.known[them[1]] = them[3]
        if self.tv.args.known:
            json.dump({k.hex(): v.hex() for k, v in self.tv.known.items()}, open(self.tv.args.known, "w"))
        say(event="paired", name=them[17][7:].decode())
        signed = hkdf(s["key"], "Pair-Setup-Accessory-Sign-Salt", "Pair-Setup-Accessory-Sign-Info") + self.tv.id + self.tv.public
        us = tlv([(1, self.tv.id), (3, self.tv.public), (10, self.tv.key.sign(signed))])
        return tlv([(6, b"\6"), (5, box.encrypt(nonce(b"PS-Msg06"), us, None))])

    def pair_verify(self, ask):
        if ask[6] == b"\1":
            ours = X25519PrivateKey.generate()
            self.theirs, self.ours = ask[3], ours.public_key().public_bytes(*RAW)
            self.shared = ours.exchange(X25519PublicKey.from_public_bytes(self.theirs))
            self.box = ChaCha20Poly1305(hkdf(self.shared, "Pair-Verify-Encrypt-Salt", "Pair-Verify-Encrypt-Info"))
            us = tlv([(1, self.tv.id), (10, self.tv.key.sign(self.ours + self.tv.id + self.theirs))])
            return tlv([(6, b"\2"), (3, self.ours), (5, self.box.encrypt(nonce(b"PV-Msg02"), us, None))]), None
        them = untlv(self.box.decrypt(nonce(b"PV-Msg03"), ask[5], None))
        if them[1] not in self.tv.known:
            return tlv([(6, b"\4"), (7, b"\2")]), None
        Ed25519PublicKey.from_public_bytes(self.tv.known[them[1]]).verify(them[10], self.theirs + them[1] + self.ours)
        control = lambda name: hkdf(self.shared, "Control-Salt", f"Control-{name}-Encryption-Key")
        return tlv([(6, b"\4")]), (control("Write"), control("Read"))

    def setup(self, ask, path):
        if "streams" not in ask:
            if self.args.apple == "fairplay":
                raise Refuse("403 Forbidden")
            self.path = path
            assert ask["timingProtocol"] == "NTP" and ask["isScreenMirroringSession"] is True
            threading.Thread(target=self.ask_time, args=(ask["timingPort"],), daemon=True).start()
            events = socket.create_server((self.args.address, 0))
            threading.Thread(target=self.events, args=(events,), daemon=True).start()
            return plistlib.dumps({"eventPort": events.getsockname()[1], "timingPort": 0}, fmt=plistlib.FMT_BINARY)
        stream = ask["streams"][0]
        if stream["type"] == 96:
            assert (stream["ct"], stream["spf"], stream["sr"], stream["audioFormat"]) == (2, 352, 44100, 0x40000)
            by_connection = "streamConnections" in ask["streams"][0]
            if self.args.apple:
                assert path == self.path and path.endswith(f"/{stream['streamConnectionID']}") and stream["redundantAudio"] == 2
                if by_connection == (self.args.apple == "plain"):
                    raise Refuse("400 Bad Request")
                if by_connection:
                    assert "controlPort" not in stream
                    stream["controlPort"] = stream["streamConnections"]["streamConnectionTypeRTCP"]["streamConnectionKeyPort"]
            else:
                assert not by_connection
            if self.args.no_sound:
                return plistlib.dumps({}, fmt=plistlib.FMT_BINARY)
            self.sounds += 1
            say(event="sound", latency=stream["latencyMax"])
            data, control = (socket.socket(socket.AF_INET, socket.SOCK_DGRAM) for _ in range(2))
            for s in (data, control):
                s.bind((self.args.address, 0))
                self.open.append(s)
            threading.Thread(target=self.sound, args=(data, control, stream), daemon=True).start()
            if by_connection:
                kinds = {"RTP": data, "RTCP": control}
                ports = {f"streamConnectionType{k}": {"streamConnectionKeyPort": s.getsockname()[1]} for k, s in kinds.items()}
                return plistlib.dumps({"streams": [{"type": 96, "streamConnections": ports}]}, fmt=plistlib.FMT_BINARY)
            return plistlib.dumps({"streams": [{"type": 96, "dataPort": data.getsockname()[1], "controlPort": control.getsockname()[1]}]}, fmt=plistlib.FMT_BINARY)
        assert stream["type"] == 110
        if self.args.needs_sound and not self.sounds:
            raise Refuse("400 Bad Request")
        say(event="picture", latency=stream["latencyMs"])
        self.pictures += 1
        data = socket.create_server((self.args.address, 0))
        data.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 4096 if self.args.hiccups else 262144)
        threading.Thread(target=self.picture, args=(data, stream["streamConnectionID"]), daemon=True).start()
        return plistlib.dumps({"streams": [{"type": 110, "dataPort": data.getsockname()[1]}]}, fmt=plistlib.FMT_BINARY)

    def sound(self, data, control, stream):
        """Puts every sample where the time packets say, and tells how early it came."""
        box, times, held = ChaCha20Poly1305(stream["shk"]), None, {}
        control.setblocking(False)
        first_session = self.tv.sessions == 0
        data.settimeout(0.5)
        out, first_at, count, spare, missing, again, loud, reported = {}, None, 0, [], 0, 0, 0, time.monotonic()
        twice = 0
        try:
            while True:
                try:
                    packet = data.recv(2048)
                    if self.args.lose and count % self.args.lose == 7 and struct.unpack(">H", packet[2:4])[0] not in held:
                        # Ask for it, as if it had not come.
                        n = struct.unpack(">H", packet[2:4])[0]
                        control.sendto(b"\x80\xd5\0\1" + struct.pack(">HH", n, 1), (self.peer, stream["controlPort"]))
                        missing, count = missing + 1, count + 1
                        packet = None
                except TimeoutError:
                    packet = None
                try:
                    while True:
                        told, _ = control.recvfrom(2048)
                        if told[1] == 0xD6:
                            again += 1
                            held[struct.unpack(">H", told[6:8])[0]] = told[4:]
                        else:
                            assert len(told) == 20 and told[0] in (0x80, 0x90) and told[1:4] == b"\xd4\0\4"
                            assert times or told[0] == 0x90, "the first one has to say so"
                            early, moment, now = struct.unpack(">IQI", told[4:])
                            assert now - early & 0xFFFFFFFF == stream["latencyMax"]
                            if times:
                                # How far the clock of the sound went off since the last time.
                                drift = (moment / 2**32 - self.clock_offset() + stream["latencyMax"] / 44100 - times[1] - (now - times[0]) / 44100) * 1000
                                say(event="time", drift_ms=round(drift, 2), anew=told[0] == 0x90)
                            times = (now, moment / 2**32 - self.clock_offset() + stream["latencyMax"] / 44100)
                except BlockingIOError:
                    pass
                todo = ([packet] if packet else []) + [p for p in held.values()]
                held = {}
                for packet in todo:
                    assert len(packet) == 1448 and packet[:2] == b"\x80\x60", packet[:4]
                    at = struct.unpack(">I", packet[4:8])[0]
                    frame = box.decrypt(bytes(4) + packet[-8:], packet[12:-8], packet[4:12])
                    bits = int.from_bytes(frame, "big") >> 6
                    assert bits & 7 == 7 and bits >> 3 + 1408 * 8 == 1 << 20 | 1
                    pcm = bytearray((bits >> 3 & (1 << 1408 * 8) - 1).to_bytes(1408, "big"))
                    pcm[::2], pcm[1::2] = pcm[1::2], pcm[::2]
                    twice += at in out
                    if at in out:
                        continue
                    first_at = at if first_at is None else first_at
                    out[at] = bytes(pcm)
                    loud = max(loud, max(abs(v[0]) for v in struct.iter_unpack("<h", pcm)))
                    spare.append((times[1] + (at - times[0]) / 44100 - time.monotonic()) * 1000)
                    count += 1
                if time.monotonic() - reported >= 1 and spare:
                    spare.sort()
                    say(sound=len(spare), spare_ms=round(spare[len(spare) // 2], 1), spare_min_ms=round(spare[0], 1),
                        loudest=loud, missing=missing, again=again, twice=twice)
                    spare, missing, again, loud, twice, reported = [], 0, 0, 0, 0, time.monotonic()
        except OSError:
            pass
        except Exception as e:
            say(event="ERROR", what=f"sound: {e!r}")
        finally:
            if self.args.save_sound and out and first_session:
                with wave.open(self.args.save_sound, "wb") as f:
                    f.setparams((2, 2, 44100, 0, "NONE", ""))
                    f.writeframes(b"".join(out.get(at, bytes(1408)) for at in range(min(out), max(out) + 1, 352)))
            say(event="sound ended")

    def events(self, server):
        sock, _ = server.accept()
        self.open.append(sock)
        channel = Channel(sock)
        event = lambda name: hkdf(self.shared, "Events-Salt", f"Events-{name}-Encryption-Key")
        channel.encrypt(event("Read"), event("Write"))
        try:
            for n in range(1, 10**6):
                channel.send(f"POST /command RTSP/1.0\r\nCSeq: {n}\r\nContent-Length: 2000\r\n\r\n".encode() + bytes(2000))
                first, headers, _ = channel.message()
                assert first[1] == "200" and headers["cseq"] == str(n)
                time.sleep(1)
        except (EOFError, OSError):
            pass
        except Exception as e:
            say(event="ERROR", what=f"events: {e!r}")

    def ask_time(self, port):
        sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        sock.settimeout(1)
        for n in range(8):
            mine = struct.pack(">Q", time.monotonic_ns())
            sock.sendto(b"\x80\xd2" + struct.pack(">H", n) + bytes(20) + mine, (self.peer, port))
            reply = sock.recv(64)
            assert reply[:2] == b"\x80\xd3" and reply[8:16] == mine
            self.offset = struct.unpack(">Q", reply[24:32])[0] / 2**32 - time.monotonic()
            self.asked.set()
            time.sleep(0.5)

    def clock_offset(self):
        """Their clock minus ours, in seconds."""
        assert self.asked.wait(5), "nobody says what time it is"
        return self.offset

    def picture(self, server, stream):
        sock, _ = server.accept()
        self.open.append(sock)
        self.tv.sessions += 1
        first_session = self.tv.sessions == 1
        started = reported = paused = time.monotonic()
        box = ChaCha20Poly1305(hkdf(self.shared, f"DataStream-Salt{stream}", "DataStream-Output-Encryption-Key"))
        out = open(self.args.save, "wb") if self.args.save and first_session else None
        count = frames = keys = size = alive = 0
        # Apple's own devices leave the start of NTP's time out here.
        offset = self.clock_offset() - (2208988800 if self.args.apple else 0)
        last, slack, parameters = 0, [], False
        try:
            while True:
                now = time.monotonic()
                if first_session and self.args.stall and now - started > self.args.stall:
                    say(event="not reading any more")
                    time.sleep(60)
                if first_session and self.args.drop and now - started > self.args.drop:
                    say(event="dropping the connection")
                    for s in list(self.open):
                        s.shutdown(socket.SHUT_RDWR)
                    return
                if self.args.hiccups and now - paused > 1:
                    time.sleep(self.args.hiccups)
                    paused = time.monotonic()
                header = exactly(sock, 128)
                length, kind, flags = struct.unpack("<IBB", header[:6])
                body = exactly(sock, length)
                moment = struct.unpack("<Q", header[8:16])[0]
                if kind == 2:
                    alive += 1
                    continue
                if kind == 1:
                    n = struct.unpack(">H", body[6:8])[0]
                    m = struct.unpack(">H", body[9 + n:11 + n])[0]
                    sps, pps = body[8:8 + n], body[11 + n:11 + n + m]
                    assert sps[0] & 31 == 7 and pps[0] & 31 == 8 and body[1:4] == sps[1:4]
                    say(event="parameters", profile=sps[1:4].hex(), size=struct.unpack("<ff", header[56:64]))
                    parameters = True
                    if out:
                        out.write(b"\0\0\0\1" + sps + b"\0\0\0\1" + pps)
                    continue
                assert parameters and moment > last, "time must go forward"
                last = moment
                plain = box.decrypt(nonce(count), body, header)
                count += 1
                frames += 1
                size += len(plain)
                keys += flags == 0x10
                slack.append((moment / 2**32 - time.monotonic() - offset) * 1000)
                i = units = 0
                while i < len(plain):
                    n = struct.unpack(">I", plain[i:i + 4])[0]
                    assert (plain[i + 4] & 31 == 5) == (flags == 0x10)
                    if out:
                        out.write(b"\0\0\0\1" + plain[i + 4:i + 4 + n])
                    i, units = i + 4 + n, units + 1
                assert i == len(plain) and units == 1, "one slice per picture"
                if now - reported >= 1:
                    slack.sort()
                    say(session=self.tv.sessions, fps=frames, keys=keys, kbps=size * 8 // 1000, alive=alive,
                        spare_ms=round(slack[len(slack) // 2], 1), spare_min_ms=round(slack[0], 1), late=sum(s < 0 for s in slack))
                    reported, frames, keys, size, slack = now, 0, 0, 0, []
        except (EOFError, OSError):
            say(event="picture ended")
        except Exception as e:
            say(event="ERROR", what=f"picture: {e!r}")
        finally:
            if out:
                out.close()


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--address", default="127.0.0.1")
parser.add_argument("--port", type=int, default=7000)
parser.add_argument("--apple", nargs="?", const="new", choices=["new", "plain", "old", "fairplay"],
                    help="behave like an Apple TV: a new one, one that wants ports told the plain way, one without HomeKit pairing, one that demands FairPlay")
parser.add_argument("--pin", default="1234")
parser.add_argument("--identity", help="any text; the same one gives the same keys")
parser.add_argument("--known", help="remember who paired with us in this file")
parser.add_argument("--save", help="write the received H.264 here")
parser.add_argument("--save-sound", help="write the received sound here, as WAV")
parser.add_argument("--needs-sound", action="store_true", help="refuse a picture that comes without sound")
parser.add_argument("--no-sound", action="store_true", help="do not take any sound")
parser.add_argument("--lose", type=int, help="pretend to lose one sound packet in this many")
parser.add_argument("--stall", type=float, help="stop reading the picture after this many seconds")
parser.add_argument("--hiccups", type=float, help="take nothing for this many seconds, every second")
parser.add_argument("--drop", type=float, help="close everything after this many seconds")
Tv(parser.parse_args()).serve()
