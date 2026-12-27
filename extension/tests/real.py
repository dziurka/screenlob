# SPDX-License-Identifier: GPL-3.0-only
"""What the tests with a real engine share: a pretend TV with a real browser."""
import os
import subprocess
import sys
from pathlib import Path

import driver

sys.path.insert(0, str(driver.ROOT.parent / 'packaging/tests'))
from tvs import CAST, Tv  # noqa: E402

ENGINE = Path(os.environ['ENGINE']).resolve()
PROFILE = driver.DIR / 'browser'


def pretend_tv(**more):
    return Tv('Pretend TV', cast=True, airplay=True,
              browser=f'firefox --headless --no-remote --profile {PROFILE}', **more)


def start_engine(shell):
    PROFILE.mkdir()
    (PROFILE / 'user.js').write_text(
        'user_pref("media.peerconnection.ice.obfuscate_host_addresses", false);\n'
        'user_pref("media.autoplay.default", 0);\n'
        'user_pref("datareporting.policy.dataSubmissionEnabled", false);\n')
    shell.engine = subprocess.Popen(
        [ENGINE, 'serve'], stdout=(driver.DIR / 'engine.log').open('w'),
        stderr=subprocess.STDOUT)
    shell.wait(lambda: shell.js('T.ext._caster.engine.knowsPurposes'), 'the engine')


def state(shell):
    return shell.js('T.ext._caster.state')


def wait_state(shell, wanted, seconds=30, **more):
    def check():
        now = state(shell)
        return now['state'] == wanted and all(now[k] == v for k, v in more.items())
    try:
        shell.wait(check, wanted, seconds)
    except AssertionError as error:
        raise AssertionError(f'{error}\n  engine: {state(shell)}') from None


def wait_for_tv(shell):
    """It serves one visitor and starts again."""
    listening = f':{CAST:04X} 00000000:0000 0A'
    shell.wait(lambda: listening in Path('/proc/net/tcp').read_text(), 'the TV')
