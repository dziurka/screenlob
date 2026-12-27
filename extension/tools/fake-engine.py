#!/usr/bin/python3
# SPDX-License-Identifier: GPL-3.0-only
"""A stand-in for the casting engine: speaks its D-Bus contract, casts nothing.

Every TV in the list plays a different story, see TVS below. For tests there is
a second interface, FAKE, that puts the engine into any state at once.
With --old it cannot change the protocol of a running cast, nor tell the steps.
Calls are printed, one JSON line each. Ctrl+C ends it.
"""
import json
import re
import signal
import sys
import time

from gi.repository import Gio, GLib

NAME = 'io.github.dziurka.Screenlob.Engine1'
PATH = '/io/github/dziurka/Screenlob/Engine1'
FAKE = 'io.github.dziurka.Screenlob.Fake1'
RECONNECT_SECONDS = 30
CONNECT_SECONDS = 1.5
PIN = '1234'

XML = f'''
<node>
  <interface name="{NAME}">
    <property name="Version" type="u" access="read"/>
    <property name="Devices" type="aa{{sv}}" access="read"/>
    <property name="State" type="a{{sv}}" access="read"/>
    <property name="Quality" type="a{{sv}}" access="read"/>
    <method name="StartDiscovery"/>
    <method name="StopDiscovery"/>
    <method name="Start">
      <arg name="device" type="s" direction="in"/>
      <arg name="options" type="a{{sv}}" direction="in"/>
    </method>
    <method name="SetMode"><arg name="options" type="a{{sv}}" direction="in"/></method>
    <method name="SetSound"><arg name="sound" type="s" direction="in"/></method>
    <method name="SetProtocol"><arg name="protocol" type="s" direction="in"/></method>
    <method name="SubmitPin"><arg name="pin" type="s" direction="in"/></method>
    <method name="Stop"/>
  </interface>
  <interface name="{FAKE}">
    <method name="SetState"><arg name="state" type="a{{sv}}" direction="in"/></method>
    <method name="SetDevices"><arg name="count" type="i" direction="in"/></method>
    <method name="SetHidden"><arg name="devices" type="as" direction="in"/></method>
    <method name="SetQuality"><arg name="quality" type="a{{sv}}" direction="in"/></method>
    <method name="FailNextCall"/>
  </interface>
</node>'''

# id: name, protocols {key: (sound, needs_pairing)}, story
TVS = {
    'living': ('Living Room TV', {
        'web': (True, False), 'cast': (True, False), 'airplay': (True, False)}, 'works'),
    'silent': ('Bedroom TV (no sound)', {'airplay': (False, False)}, 'works'),
    'pin': (f'Office TV (PIN {PIN})', {
        'airplay': (True, True), 'web': (True, False)}, 'pin'),
    'flaky': ('Kitchen TV (loses signal)', {'web': (True, False)}, 'flaky'),
    'dead': ('Garage TV (switched off)', {'web': (True, False)}, 'dead'),
}

# This one fails when it is chosen during a cast.
BROKEN = ('living', 'airplay')


def variant(value):
    if isinstance(value, bool):
        return GLib.Variant('b', value)
    if isinstance(value, int):
        return GLib.Variant('x', value)
    return GLib.Variant('s', value)


class Engine:
    def __init__(self, bus, old):
        self.bus = bus
        self.old = old
        self.hidden = set()
        self.before = None      # the protocol to go back to, while switching
        self.visible = []
        self.state = {'state': 'idle'}
        self.quality = {}
        self.options = {}
        self.timers = []
        self.fail_next = False
        xml = re.sub(r'.*"SetProtocol".*\n', '', XML) if old else XML
        for interface in Gio.DBusNodeInfo.new_for_xml(xml).interfaces:
            bus.register_object(PATH, interface, self.on_call, self.on_get, None)

    # D-Bus side

    def on_get(self, _bus, _sender, _path, _interface, name):
        return {
            'Version': GLib.Variant('u', 1),
            'Devices': self.devices_variant(),
            'State': self.state_variant(),
            'Quality': self.quality_variant(),
        }[name]

    def on_call(self, _bus, _sender, _path, _interface, method, args, invocation):
        values = args.unpack()
        print(json.dumps([method, *values]), flush=True)
        if self.fail_next and method != 'FailNextCall':
            self.fail_next = False
            invocation.return_dbus_error(f'{NAME}.Failed', 'asked to fail')
            return
        try:
            getattr(self, method)(*values)
            invocation.return_value(None)
        except RuntimeError as error:
            invocation.return_dbus_error('org.freedesktop.DBus.Error.Failed', str(error))
        except ValueError as error:
            invocation.return_dbus_error(f'{NAME}.InvalidArgs', str(error))

    def devices_variant(self):
        return GLib.Variant('aa{sv}', [{
            'id': GLib.Variant('s', key),
            'name': GLib.Variant('s', TVS[key][0]),
            'protocols': GLib.Variant('a{sa{sv}}', {
                protocol: {'sound': variant(sound), 'needs_pairing': variant(pairing)}
                for protocol, (sound, pairing) in TVS[key][1].items()}),
        } for key in self.visible])

    def state_variant(self):
        return GLib.Variant('a{sv}', {k: variant(v) for k, v in self.state.items()})

    def quality_variant(self):
        return GLib.Variant('a{sv}', {k: GLib.Variant('u', v) for k, v in self.quality.items()})

    def announce(self, name, value):
        self.bus.emit_signal(
            None, PATH, 'org.freedesktop.DBus.Properties', 'PropertiesChanged',
            GLib.Variant('(sa{sv}as)', (NAME, {name: value}, [])))

    def set_state(self, state, **extra):
        for timer in self.timers:
            GLib.source_remove(timer)
        self.timers = []
        kept = {k: v for k, v in self.state.items()
                if k in ('device', 'mode', 'sound', 'protocol', 'protocol_wanted')}
        self.state = {'state': state} if state == 'idle' else {**kept, 'state': state, **extra}
        self.announce('State', self.state_variant())

    def after(self, seconds, action):
        def run():
            self.timers.remove(timer)
            action()
            return GLib.SOURCE_REMOVE
        timer = GLib.timeout_add(int(seconds * 1000), run)
        self.timers.append(timer)

    # The contract

    def StartDiscovery(self):
        def find(key):
            if key not in self.visible and key not in self.hidden:
                self.visible.append(key)
                self.announce('Devices', self.devices_variant())
            return GLib.SOURCE_REMOVE
        for delay, key in enumerate(TVS):
            GLib.timeout_add(150 * (delay + 1), find, key)

    def StopDiscovery(self):
        pass

    def Start(self, device, options):
        if device not in TVS:
            raise ValueError(f'no such device: {device}')
        self.check_mode(options)
        if not re.fullmatch('([0-9A-Z]{8}|dashcast)?', options.get('receiver', '')):
            raise ValueError('no such receiver')
        self.before = None
        retry = self.state['state'] == 'reconnecting'
        self.options = options
        self.state = {
            'device': device,
            'mode': options['mode'],
            'sound': options.get('sound', 'tv'),
            'protocol': options.get('protocol') or next(iter(TVS[device][1])),
        }
        if not self.old:
            self.state['protocol_wanted'] = options.get('protocol', '')
        self.connect()
        story = TVS[device][2]
        if story == 'pin':
            self.after(1, lambda: self.set_state('needs_pin'))
        elif story == 'dead':
            self.after(3, lambda: self.set_state(
                'stopped', reason='tv_unreachable', detail='fake: no answer'))
        else:
            def show_picture():
                self.set_state('casting')
                if story == 'flaky' and not retry:
                    self.after(8, self.lose_signal)
            self.after(CONNECT_SECONDS, show_picture)

    def connect(self):
        """Tells the steps one after another."""
        if self.old:
            self.set_state('connecting')
            return
        self.set_state('connecting', step='finding')
        for number, step in enumerate(('opening', 'waiting_for_picture'), 1):
            self.after(CONNECT_SECONDS * number / 3, lambda step=step: self.tell_step(step))

    def tell_step(self, step):
        self.state['step'] = step
        self.announce('State', self.state_variant())

    def SetProtocol(self, protocol):
        device = self.state.get('device')
        if self.state['state'] != 'casting':
            raise RuntimeError('not casting')
        if protocol and protocol not in TVS[device][1]:
            raise ValueError(f'this TV has no {protocol}')
        self.state['protocol_wanted'] = protocol
        self.forget_failure()
        new = protocol or next(iter(TVS[device][1]))
        if new == self.state['protocol']:
            self.announce('State', self.state_variant())
            return
        self.before = self.state['protocol']
        self.state['protocol'] = new
        self.connect()
        if (device, new) == BROKEN:
            self.after(CONNECT_SECONDS, lambda: self.go_back('refused'))
        elif TVS[device][1][new][1]:
            self.after(CONNECT_SECONDS, lambda: self.set_state('needs_pin'))
        else:
            self.after(CONNECT_SECONDS, self.arrive)

    def forget_failure(self):
        self.state.pop('protocol_failed', None)
        self.state.pop('protocol_failed_reason', None)

    def arrive(self):
        self.before = None
        self.set_state('casting')

    def go_back(self, reason):
        failed, self.state['protocol'] = self.state['protocol'], self.before
        self.before = None
        self.set_state('casting', protocol_failed=failed, protocol_failed_reason=reason)

    def lose_signal(self):
        self.set_state('reconnecting', deadline=int(time.time()) + RECONNECT_SECONDS)
        self.after(RECONNECT_SECONDS, lambda: self.set_state(
            'stopped', reason='tv_unreachable', detail='fake: gave up'))

    def SetMode(self, options):
        self.check_mode(options)
        self.state['mode'] = options['mode']
        self.forget_failure()
        self.announce('State', self.state_variant())

    def SetSound(self, sound):
        if sound not in ('tv', 'computer'):
            raise ValueError(sound)
        self.state['sound'] = sound
        self.forget_failure()
        self.announce('State', self.state_variant())

    def SubmitPin(self, pin):
        if pin == PIN:
            self.arrive()
        elif self.before:
            self.go_back('wrong_pin')
        else:
            self.set_state('needs_pin', reason='wrong_pin')

    def Stop(self):
        self.before = None
        self.set_state('stopped', reason='user')

    def check_mode(self, options):
        needed = {'desktop': 'position', 'mirror': 'connector', 'window': 'window'}
        mode = options.get('mode')
        if mode not in needed or not options.get(needed[mode]):
            raise ValueError(f'bad options: {options}')

    # For tests

    def SetState(self, state):
        state = dict(state)
        self.state = {}
        self.set_state(state.pop('state'), **state)

    def SetDevices(self, count):
        self.visible = list(TVS)[:count]
        self.announce('Devices', self.devices_variant())

    def SetHidden(self, devices):
        """These TVs are gone, and no search finds them."""
        self.hidden = set(devices)
        self.visible = [key for key in self.visible if key not in self.hidden]
        self.announce('Devices', self.devices_variant())

    def SetQuality(self, quality):
        self.quality = quality
        self.announce('Quality', self.quality_variant())

    def FailNextCall(self):
        self.fail_next = True


def main():
    loop = GLib.MainLoop()
    bus = Gio.bus_get_sync(Gio.BusType.SESSION)
    Engine(bus, '--old' in sys.argv)
    Gio.bus_own_name_on_connection(
        bus, NAME, Gio.BusNameOwnerFlags.DO_NOT_QUEUE,
        lambda *_: print('"ready"', flush=True),
        lambda *_: sys.exit('The bus name is taken, or the bus is gone.'))
    for number in (signal.SIGINT, signal.SIGTERM):
        GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, number, loop.quit)
    loop.run()


if __name__ == '__main__':
    main()
