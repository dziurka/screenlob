# SPDX-License-Identifier: GPL-3.0-only
"""install.sh on its own, as "curl … | bash": good and bad downloads, from this computer."""
import functools
import os
import shutil
import subprocess
import threading
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import package
from package import EXTENSION, HOME, SERVICE, driver

SITE = HOME / 'site'
ARCHIVE = Path(os.environ['ARCHIVE'])
server = None


def pipe(address):
    env = {k: v for k, v in os.environ.items() if k != 'SCREENLOB_RELEASES'}
    if address is not None:
        env['SCREENLOB_RELEASES'] = address
    result = subprocess.run(['bash'], input=(package.FOLDER / 'install.sh').read_text(),
                            text=True, capture_output=True, env=env, cwd=HOME)
    print(result.stdout, result.stderr, flush=True)
    return result


def refused(result, text):
    assert result.returncode != 0 and text in result.stderr, result
    assert not SERVICE.exists() and not EXTENSION.exists() and not package.ENGINE.exists()


def address():
    return f'http://127.0.0.1:{server.server_address[1]}'


def test_no_network(shell):
    global server
    package.unpack()
    refused(pipe(None), 'Could not download https://github.com/dziurka/screenlob/')
    # The same as a file somewhere, without the rest.
    alone = HOME / 'alone'
    alone.mkdir()
    shutil.copy(package.FOLDER / 'install.sh', alone)
    refused(subprocess.run([alone / 'install.sh'], text=True, capture_output=True),
            'Could not download')
    SITE.mkdir()
    server = ThreadingHTTPServer(
        ('127.0.0.1', 0), functools.partial(SimpleHTTPRequestHandler, directory=SITE))
    threading.Thread(target=server.serve_forever, daemon=True).start()


def test_bad_downloads(shell):
    refused(pipe(address()), 'Could not download')
    refused(pipe('http://localhost.example'), 'Could not download')
    sums = SITE / 'SHA256SUMS'
    sums.write_text('<html>not found</html>\n')
    refused(pipe(address()), 'does not look right')
    sums.write_text(f'{"0" * 64}  ../../evil.tar.gz\n')
    refused(pipe(address()), 'does not look right')
    shutil.copy(ARCHIVE, SITE)
    sums.write_text(f'{"0" * 64}  {ARCHIVE.name}\n')
    refused(pipe(address()), 'damaged')
    # Cut off in the middle, as a lost connection would.
    text = (package.FOLDER / 'install.sh').read_text()
    half = subprocess.run(['bash'], input=text[:len(text) * 3 // 4], text=True, capture_output=True)
    refused(subprocess.CompletedProcess([], 1, half.stdout, half.stderr), '')


def test_good_download(shell):
    (SITE / 'SHA256SUMS').write_text(subprocess.check_output(
        ['sha256sum', ARCHIVE.name], cwd=ARCHIVE.parent, text=True))
    result = pipe(address())
    assert result.returncode == 0 and 'Installed: Screenlob' in result.stdout, result
    assert SERVICE.exists() and EXTENSION.exists()
    shell.start()
    shell.wait(lambda: package.engine_runs(shell), 'the engine')


driver.main(globals())
