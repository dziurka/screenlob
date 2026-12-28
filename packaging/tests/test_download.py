# SPDX-License-Identifier: GPL-3.0-only
"""install.sh on its own, as "curl … | bash": good and bad downloads, from this computer."""
import os
import shutil
import subprocess
from concurrent.futures import ThreadPoolExecutor

import package
from package import ARCHIVE, EXTENSION, HOME, SERVICE, driver

SITE = HOME / 'site'
SITE.mkdir()
SERVER = package.serve(SITE)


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
    nothing_installed()


def nothing_installed():
    assert not SERVICE.exists() and not EXTENSION.exists() and not package.ENGINE.exists()


def test_no_network(shell):
    package.unpack()
    alone = HOME / 'alone'
    alone.mkdir()
    shutil.copy(package.FOLDER / 'install.sh', alone)
    # This network swallows everything, so each of them tries for 45 seconds.
    # The second is the same as a file somewhere, without the rest.
    with ThreadPoolExecutor() as pool:
        piped = pool.submit(pipe, None)
        file = pool.submit(subprocess.run, [alone / 'install.sh'], text=True, capture_output=True)
    refused(piped.result(), 'Could not download https://github.com/dziurka/screenlob/')
    refused(file.result(), 'Could not download')


def test_bad_downloads(shell):
    refused(pipe(SERVER), 'Could not download')
    # Not because there is no such address, but because it is not encrypted.
    refused(pipe('http://localhost.example'), 'disabled')
    sums = SITE / 'SHA256SUMS'
    sums.write_text('<html>not found</html>\n')
    refused(pipe(SERVER), 'does not look right')
    sums.write_text(f'{"0" * 64}  ../../evil.tar.gz\n')
    refused(pipe(SERVER), 'does not look right')
    shutil.copy(ARCHIVE, SITE)
    sums.write_text(f'{"0" * 64}  {ARCHIVE.name}\n')
    refused(pipe(SERVER), 'damaged')
    # Cut off in the middle, as a lost connection would.
    text = (package.FOLDER / 'install.sh').read_text()
    half = subprocess.run(['bash'], input=text[:len(text) * 3 // 4], text=True, capture_output=True)
    assert half.stdout == '', half
    nothing_installed()


def test_good_download(shell):
    package.write_sums(SITE, ARCHIVE.name)
    result = pipe(SERVER)
    assert result.returncode == 0 and 'Installed in your home folder' in package.said(result), result
    assert SERVICE.exists() and EXTENSION.exists()
    shell.start()
    shell.wait(lambda: package.engine_runs(shell), 'the engine')


driver.main(globals())
