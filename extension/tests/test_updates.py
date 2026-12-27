# SPDX-License-Identifier: GPL-3.0-only
"""The daily question for a newer version, asked to a pretend GitHub on this computer."""
import json
import re
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import driver

PAGE = 'https://github.com/dziurka/screenlob/'
NEW = {'tag_name': 'v7.1.0', 'html_url': PAGE + 'releases/tag/v7.1.0'}
SCRIPT = driver.DIR / '.local/lib/screenlob/update.sh'
OFFER = 'Screenlob 7.1.0 is available'
LIVING = {'device': 'living', 'mode': 'desktop', 'sound': 'tv', 'protocol': 'web'}

asked = []
answer = (200, NEW)


class GitHub(BaseHTTPRequestHandler):
    def do_GET(self):
        asked.append(dict(self.headers))
        code, body = answer
        self.send_response(code)
        self.end_headers()
        self.wfile.write(body if isinstance(body, bytes) else json.dumps(body).encode())

    def log_message(self, *_args):
        pass


server = ThreadingHTTPServer(('127.0.0.1', 0), GitHub)
threading.Thread(target=server.serve_forever, daemon=True).start()


def told(shell):
    return shell.js('''Main.messageTray.getSources().filter(s => s.title === 'Screenlob')
        .flatMap(s => s.notifications.map(n => [n.title, n.body ?? '', n.actions.map(a => a.label)]))''')


def ask_again(shell, code, body, forget=True):
    """As if a day had passed."""
    global answer
    answer = (code, body)
    before = len(asked)
    shell.setting('check-for-updates', 'false')
    if forget:
        shell.setting('offered-update', "''")
    shell.setting('last-update-check', '0')
    time.sleep(0.3)
    shell.js('T.ext._updater._notifier.clear()')
    shell.setting('check-for-updates', 'true')
    shell.wait(lambda: len(asked) > before, 'the question')
    time.sleep(0.5)


def test_waits_after_login(shell):
    shell.start_engine()
    shell.setting('update-address-for-tests', f'http://127.0.0.1:{server.server_address[1]}/latest')
    assert not asked and shell.js('T.ext._updater._timeoutId') > 0
    shell.js('T.opened = []; T.ext._updater._open = page => T.opened.push(page); true')


def test_offer(shell):
    ask_again(shell, 200, NEW)
    assert told(shell) == [[OFFER, '', ['Update', 'What’s New']]], told(shell)
    sent = asked[-1]
    assert sent['User-Agent'] == 'Screenlob'
    assert set(sent) <= {'Host', 'User-Agent', 'Accept-Encoding', 'Connection'}, sent
    assert abs(int(re.sub(r'int64 ', '', shell.setting('last-update-check'))) - time.time()) < 5
    shell.js('T.press_action("What’s New")')
    assert shell.js('T.opened') == [NEW['html_url']]


def test_once_a_day_and_once_a_version(shell):
    before = len(asked)
    shell.extension('disable')
    shell.extension('enable')
    shell.js('T.opened = []; T.ext._updater._open = page => T.opened.push(page); true')
    time.sleep(2)
    assert len(asked) == before, 'asked today already'
    ask_again(shell, 200, NEW, forget=False)
    assert told(shell) == []


def test_nothing_to_offer(shell):
    for code, body in ((404, {}), (500, NEW), (200, b'<html>'), (200, []), (200, {**NEW, 'prerelease': True}),
                       (200, {**NEW, 'draft': True}), (200, {**NEW, 'tag_name': 'v0.0.9'}),
                       (200, {**NEW, 'tag_name': 'v0.3.0'}), (200, {**NEW, 'tag_name': 'v7.1.0-beta'}),
                       (200, {**NEW, 'tag_name': None})):
        ask_again(shell, code, body)
        assert told(shell) == [], (code, body)


def test_numbers_not_letters(shell):
    ask_again(shell, 200, {**NEW, 'tag_name': 'v0.10.0', 'html_url': 'https://example.org/'})
    assert told(shell)[0][0] == 'Screenlob 0.10.0 is available'
    shell.js('T.press_action("What’s New")')
    assert shell.js('T.opened').pop() == PAGE + 'releases/latest', 'only our own pages'


def test_not_while_casting(shell):
    shell.set_state('casting', **LIVING)
    ask_again(shell, 200, NEW)
    assert told(shell) == []
    shell.set_state('stopped', reason='user')
    shell.wait(lambda: told(shell), 'the offer')
    assert told(shell)[0][0] == OFFER


def test_no_script(shell):
    shell.js('T.press_action("Update")')
    shell.wait(lambda: shell.js('T.opened').pop() == NEW['html_url'], 'the page')


def script(text):
    SCRIPT.parent.mkdir(parents=True, exist_ok=True)
    SCRIPT.write_text('#!/bin/bash\n' + text)
    SCRIPT.chmod(0o755)


def test_update_fails(shell):
    sentence = 'Something is missing: ' + 'a long explanation, ' * 12 + 'and its end.'
    script(f'echo "$#" >&2; echo out; echo "{sentence}" >&2; exit 3\n')
    ask_again(shell, 200, NEW)
    shell.js('T.press_action("Update")')
    shell.wait(lambda: told(shell) and told(shell)[0][0] == 'Screenlob could not be updated', 'the news')
    assert told(shell)[0][1] == sentence


def test_update_that_does_not_start(shell):
    name = driver.add_build('7.1.0', lambda folder: (folder / 'extension.js').write_text('nonsense('))
    script(f'echo {name} >"{driver.EXTENSION}/current.new"\n'
           f'mv "{driver.EXTENSION}/current.new" "{driver.EXTENSION}/current"\n')
    old = driver.build().name
    ask_again(shell, 200, NEW)
    shell.js('T.press_action("Update")')
    shell.wait(lambda: told(shell) and told(shell)[0][0] == 'Screenlob could not be updated', 'the news')
    assert shell.js('T.loader._running.name') == old
    driver.choose_build(old)


def test_update_works(shell):
    name = driver.add_build('7.1.0')
    script(f'echo {name} >"{driver.EXTENSION}/current.new"\n'
           f'mv "{driver.EXTENSION}/current.new" "{driver.EXTENSION}/current"\n')
    ask_again(shell, 200, NEW)
    shell.js('T.press_action("Update")')
    shell.wait(lambda: told(shell) and told(shell)[0][0] == 'Screenlob is updated', 'the news')
    assert told(shell)[0][1] == '' and shell.js('T.loader._running.name') == name
    assert shell.setting('updating-from') == "''"


def test_switched_off(shell):
    shell.setting('check-for-updates', 'false')
    shell.setting('last-update-check', '0')
    before = len(asked)
    time.sleep(2)
    assert len(asked) == before and shell.js('T.ext._updater._timeoutId') == 0


def test_log(shell):
    complaints = shell.complaints('does not start', 'SyntaxError')
    assert not complaints, '\n'.join(complaints)


driver.main(globals())
