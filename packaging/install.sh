#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Installs Screenlob, or updates it, for the current user only. No sudo.
# Lives in the archive made by build.sh, next to the files it copies. On its own,
# as "curl ADDRESS/install.sh | bash", it downloads that archive first.

set -eu

# Where the archive and SHA256SUMS are downloaded from. Empty: switched off. After
# publication: https://github.com/dziurka/screenlob/releases/latest/download
RELEASES=${SCREENLOB_RELEASES-}

problems=()     # these stop the installation
warnings=()     # these do not
packages=()     # what Solus calls the missing parts

need_plugin() { # ELEMENT PACKAGE
    gst-inspect-1.0 --exists "$1" 2>/dev/null && return
    problems+=("brakuje elementu GStreamera: $1")
    packages+=("$2")
}

check_computer() {
    [ "$(id -u)" -ne 0 ] || die "Uruchom to jako zwykły użytkownik, bez sudo."

    [ "$(uname -m)" = x86_64 ] ||
        problems+=("ta paczka działa tylko na procesorach x86_64, a tu jest $(uname -m)")

    local gnome
    gnome=$(gnome-shell --version 2>/dev/null | grep -oE '[0-9]+' | head -n 1 || true)
    [ "$gnome" = 50 ] || [ "$gnome" = 51 ] ||
        problems+=("potrzebny jest GNOME 50 albo 51, a tu jest: ${gnome:-brak GNOME Shell}")

    local missing
    missing=$(LC_ALL=C ldd "$here/screenlob" 2>&1 | grep 'not found' || true)
    if [ -n "$missing" ]; then
        problems+=("brakuje bibliotek systemowych:"$'\n'"$missing")
        packages+=(gstreamer gstreamer-plugins-base)
    fi

    if command -v gst-inspect-1.0 >/dev/null; then
        need_plugin pipewiresrc gstreamer-plugin-pipewire
        need_plugin appsink gstreamer-plugins-base
        need_plugin videoconvertscale gstreamer-plugins-base
        need_plugin opusenc gstreamer-plugins-base
        need_plugin videocrop gstreamer-plugins-good
        need_plugin pulsesrc gstreamer-plugins-good
        need_plugin vp8enc gstreamer-plugins-good
        need_plugin vapostproc gstreamer-plugins-bad
        need_plugin x264enc gstreamer-plugins-ugly
        gst-inspect-1.0 --exists vavp8enc 2>/dev/null ||
            gst-inspect-1.0 --exists vah264enc 2>/dev/null ||
            warnings+=("karta graficzna nie zgłasza kodowania obrazu, więc zrobi to procesor. Może być goręcej i mniej płynnie")
    else
        problems+=("brakuje programu gst-inspect-1.0")
        packages+=(gstreamer)
    fi

    local program
    for program in pw-cli pw-metadata; do
        command -v "$program" >/dev/null || {
            problems+=("brakuje programu $program")
            packages+=(pipewire)
        }
    done

    if systemctl is-active --quiet firewalld 2>/dev/null ||
        systemctl is-active --quiet ufw 2>/dev/null; then
        warnings+=("działa zapora sieciowa. Telewizor musi móc połączyć się z tym komputerem na porcie TCP 8770, a obraz idzie po UDP")
    fi
}

report_problems() {
    local line
    if [ ${#warnings[@]} -gt 0 ]; then
        for line in "${warnings[@]}"; do say "Uwaga: $line."; done
    fi
    [ ${#problems[@]} -gt 0 ] || return 0

    say "Nic nie zainstalowałem, bo:"
    for line in "${problems[@]}"; do say "  - $line"; done
    if [ ${#packages[@]} -gt 0 ]; then
        local names
        names=$(printf '%s\n' "${packages[@]}" | sort -u | tr '\n' ' ')
        say ""
        if grep -q '^ID="\?solus' /etc/os-release 2>/dev/null; then
            say "Doinstaluj brakujące części, a potem uruchom mnie jeszcze raz:"
            say ""
            say "  sudo eopkg install ${names% }"
        else
            say "Doinstaluj odpowiedniki tych pakietów z Solusa: ${names% }"
        fi
    fi
    exit 1
}

copy_files() {
    mkdir -p "$ENGINE_DIR" "$SERVICE_DIR" "$EXTENSION_DIR"

    # Put aside and renamed, so that there is never half a file.
    install -m 755 "$here/screenlob" "$ENGINE_DIR/screenlob.new"
    mv -f "$ENGINE_DIR/screenlob.new" "$ENGINE_DIR/screenlob"
    install -m 755 "$here/uninstall.sh" "$here/common.sh" "$ENGINE_DIR/"
    cp "$here"/LICENSE* "$here/credits.txt" "$here/ENGINE-VERSION" "$ENGINE_DIR/"

    local receiver environment=
    receiver=$(cat "$here/RECEIVER")
    [ -z "$receiver" ] || environment="/usr/bin/env SCREENLOB_RECEIVER=$receiver "
    cat >"$SERVICE_FILE.new" <<END
[D-BUS Service]
Name=$BUS_NAME
Exec=$environment$ENGINE_DIR/screenlob serve
END
    mv -f "$SERVICE_FILE.new" "$SERVICE_FILE"
    reload_bus

    # Whatever an older version had and this one does not has to go.
    rm -rf "${EXTENSION_DIR:?}"
    mkdir -p "$EXTENSION_DIR"
    cp -r "$here/extension/." "$EXTENSION_DIR/"
}

stop() { printf '%s\n' "$*" >&2; exit 1; }

fetch() { # FILE FOLDER
    # Nothing unencrypted, except from this computer, for tests.
    local allowed='=https'
    case $RELEASES in
    http://127.0.0.1:*) allowed='=http' ;;
    esac
    curl --proto "$allowed" --proto-redir "$allowed" --fail --location --silent --show-error \
        --retry 2 --output "$2/$1" "$RELEASES/$1" ||
        stop "Nie udało się pobrać $RELEASES/$1. Nic nie zainstalowałem."
}

# The sum comes from the same place as the archive: it finds a broken download,
# not a dishonest server.
download_and_install() {
    [ -n "$RELEASES" ] ||
        stop "Obok tego skryptu brakuje reszty paczki, a pobieranie z sieci nie jest jeszcze włączone. Rozpakuj całą paczkę i uruchom install.sh z jej folderu."
    [ "$(id -u)" -ne 0 ] || stop "Uruchom to jako zwykły użytkownik, bez sudo."
    local program
    for program in curl sha256sum tar; do
        command -v "$program" >/dev/null || stop "Brakuje programu $program."
    done

    downloads=$(mktemp -d)
    trap 'rm -rf "${downloads:?}"' EXIT

    printf 'Pobieram Screenlob…\n'
    fetch SHA256SUMS "$downloads"
    local sum name
    read -r sum name <"$downloads/SHA256SUMS" || true
    [[ $sum =~ ^[0-9a-f]{64}$ && ${name-} =~ ^screenlob-[0-9]+(\.[0-9]+)*\.tar\.gz$ ]] ||
        stop "Plik SHA256SUMS wygląda inaczej, niż powinien. Nic nie zainstalowałem."
    fetch "$name" "$downloads"
    (cd "$downloads" && printf '%s  %s\n' "$sum" "$name" | sha256sum --check --status) ||
        stop "Pobrana paczka jest uszkodzona (inna suma SHA-256). Nic nie zainstalowałem."

    tar -xzf "$downloads/$name" -C "$downloads"
    "$downloads/${name%.tar.gz}/install.sh" </dev/null
}

install_from_here() {
    check_computer
    report_problems

    local updating=
    [ -e "$ENGINE_DIR/screenlob" ] && updating=yes
    stop_engine
    copy_files
    set_enabled yes

    if [ -n "$updating" ]; then
        say "Zaktualizowane do wersji $(cat "$here/VERSION")."
    else
        say "Zainstalowane, wersja $(cat "$here/VERSION")."
    fi
    say ""
    say "Teraz wyloguj się i zaloguj ponownie. GNOME wczytuje nowe rozszerzenia"
    say "tylko przy logowaniu. Potem otwórz menu w prawym górnym rogu: jest tam"
    say "przycisk „Rzucanie”."
    if [ "$(gsettings get org.gnome.shell disable-user-extensions 2>/dev/null)" = true ]; then
        say ""
        say "Uwaga: rozszerzenia są teraz wyłączone w całym GNOME. Włącz je"
        say "przełącznikiem w programie Rozszerzenia."
    fi
    say ""
    say "Usuwanie:       $ENGINE_DIR/uninstall.sh"
    say "Dziennik:       journalctl --user -b -t screenlob"
}

# Last, so that half a download does nothing at all.
main() {
    local script=${BASH_SOURCE[0]-}
    here=
    [ ! -f "$script" ] || here=$(cd "$(dirname "$(readlink -f "$script")")" && pwd)
    if [ -n "$here" ] && [ -f "$here/common.sh" ] && [ -f "$here/screenlob" ]; then
        # shellcheck source=common.sh
        . "$here/common.sh"
        install_from_here
    else
        download_and_install
    fi
}

main
