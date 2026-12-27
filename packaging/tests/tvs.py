# SPDX-License-Identifier: GPL-3.0-only
"""Pretend TVs from the tools folder, announced on the hidden network."""
import json
import os
import signal
import socket
import struct
import subprocess
import sys
import threading
import time
from pathlib import Path

TOOLS = Path(__file__).resolve().parents[2] / 'tools'
DIR = Path(os.environ['TEST_DIR'])
ADDRESS = '10.99.0.1'
CAST, AIRPLAY = 18009, 17000


def name(text):
    return b''.join(bytes([len(p)]) + p for p in text.encode().split(b'.')) + b'\0'


def record(owner, kind, data):
    return owner + struct.pack('>HHIH', kind, 1, 4, len(data)) + data


def announcement(service, title, port, about):
    kind = name(f'{service}._tcp.local')
    full = bytes([len(title)]) + title.encode() + kind
    host = name('faketv.local')
    texts = b''.join(bytes([len(t)]) + t.encode() for t in about)
    records = [
        record(kind, 12, full),
        record(full, 33, struct.pack('>HHH', 0, 0, port) + host),
        record(full, 16, texts),
        record(host, 1, socket.inet_aton(ADDRESS)),
    ]
    return struct.pack('>HHHHHH', 0, 0x8400, 0, len(records), 0, 0) + b''.join(records)


class Tv:
    """One TV that speaks both Cast and AirPlay, and can be switched off."""

    def __init__(self, title='Pretend TV', cast=True, airplay=False, browser=None,
                 takes_sound=True, lacks_app=None, says_nothing=False):
        self.takes_sound = takes_sound
        self.lacks_app = lacks_app      # the ID of an app this TV cannot open
        self.says_nothing = says_nothing        # not even that it cannot
        self.browser = browser
        self.log = DIR / 'tv.log'
        self.log.touch()
        self.services = []
        self.announced = []
        if cast:
            self.services.append(self.cast)
            self.announced.append(announcement(
                '_googlecast', 'cast-1', CAST, ['id=cast-1', f'fn={title}', 'md=Pretend']))
        if airplay:
            self.services.append(self.airplay)
            self.announced.append(announcement(
                '_airplay', title, AIRPLAY, ['deviceid=air-1', 'model=Pretend']))
        self.on = False
        self.running = []

    def cast(self):
        # The one from the tools takes the live picture on 127.0.0.1 only.
        code = (TOOLS / 'fake_tv.py').read_text()
        code = code.replace('udp.bind(("127.0.0.1", 0))', 'udp.bind((args.address, 0))')
        old = """if args.refuse:
                        reply({"type": "LAUNCH_ERROR", "requestId": rid, "reason": args.refuse})"""
        assert old in code
        code = code.replace(old, f"""refuse = args.refuse
                    if body["appId"] == {self.lacks_app!r}:
                        refuse = "NOT_FOUND"
                    print("asked for", body["appId"], refuse or "", flush=True)
                    if refuse:
                        if {self.says_nothing}:
                            continue
                        reply({{"type": "LAUNCH_ERROR", "requestId": rid, "reason": refuse}})""")
        script = DIR / 'fake_tv.py'
        script.write_text(code)
        # A real one is there again at once, also when only the purpose changes.
        command = [sys.executable, script, '--address', ADDRESS, '--port', str(CAST), '--again']
        if self.lacks_app:
            command += ['--unoffered', '--receiver-id', self.lacks_app]
        return command + (['--browser', self.browser] if self.browser else [])

    def airplay(self):
        silent = [] if self.takes_sound else ['--no-sound']
        return [sys.executable, TOOLS / 'fake_airplay.py', '--address', ADDRESS,
                '--port', str(AIRPLAY), '--pin', '1234', '--identity', 'pretend',
                '--known', DIR / 'known.json', *silent]

    def switch_on(self):
        self.on = True
        threading.Thread(target=self.announce, daemon=True).start()
        for service in self.services:
            threading.Thread(target=self.keep, args=(service,), daemon=True).start()
        time.sleep(1)

    def switch_off(self):
        self.on = False
        for process in self.running:
            try:
                os.killpg(process.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass

    def announce(self):
        out = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        out.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        out.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEPORT, 1)
        out.bind(('', 5353))
        out.setsockopt(socket.IPPROTO_IP, socket.IP_MULTICAST_IF, socket.inet_aton(ADDRESS))
        while self.on:
            for packet in self.announced:
                out.sendto(packet, ('224.0.0.251', 5353))
            time.sleep(0.4)

    def keep(self, service):
        # They serve one visitor and end.
        while self.on:
            process = subprocess.Popen(service(), stdout=self.log.open('a'),
                                       stderr=subprocess.STDOUT, start_new_session=True)
            self.running.append(process)
            process.wait()
            time.sleep(0.1)

    def frames(self):
        """How many pictures have arrived so far."""
        total = 0
        for line in self.log.read_text().splitlines():
            if line.startswith('{'):
                told = json.loads(line)
                if told.get('stream') == 'video_source':
                    total += told['frames']
                total += told.get('fps', 0)
        return total
