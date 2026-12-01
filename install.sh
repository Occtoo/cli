#!/bin/sh
# Installs the Occtoo CLI on macOS or Linux from its GitHub releases:
#
#   curl -fsSL https://raw.githubusercontent.com/Occtoo/cli/main/install.sh | sh
#
# OCCTOO_VERSION picks a release, for example v0.1.0; the latest one by default.
# OCCTOO_INSTALL_DIR picks where `occtoo` goes; ~/.occtoo/bin by default.

set -eu

# Everything happens in main, called on the last line, so a download that breaks off runs nothing.
main() {
    releases=https://github.com/Occtoo/cli/releases
    version=${OCCTOO_VERSION:-latest}
    directory=${OCCTOO_INSTALL_DIR:-$HOME/.occtoo/bin}

    case "$(uname -s)" in
        Darwin) system=apple-darwin ;;
        Linux) system=unknown-linux-musl ;;
        *) fail "there is no build for $(uname -s): see $releases" ;;
    esac
    case "$(uname -m)" in
        arm64 | aarch64) cpu=aarch64 ;;
        x86_64 | amd64) cpu=x86_64 ;;
        *) fail "there is no build for $(uname -m) processors: see $releases" ;;
    esac
    case "$version" in
        latest) from=$releases/latest/download ;;
        *) from=$releases/download/$version ;;
    esac
    archive=occtoo-$cpu-$system.tar.gz

    command -v curl > /dev/null || fail "curl is needed to download the CLI"
    temporary=$(mktemp -d)
    trap 'rm -rf "$temporary"' EXIT

    echo "Downloading $archive ($version)" >&2
    curl -fsSL -o "$temporary/$archive" "$from/$archive" ||
        fail "could not download $from/$archive"
    curl -fsSL -o "$temporary/$archive.sha256" "$from/$archive.sha256" ||
        fail "could not download $from/$archive.sha256"
    (cd "$temporary" && check "$archive.sha256") ||
        fail "the download does not match its checksum: try again"

    tar -xzf "$temporary/$archive" -C "$temporary" occtoo
    mkdir -p "$directory"
    mv "$temporary/occtoo" "$directory/occtoo"
    chmod +x "$directory/occtoo"
    echo "Installed $("$directory/occtoo" --version) to $directory/occtoo" >&2

    case ":$PATH:" in
        *":$directory:"*) ;;
        *)
            echo "" >&2
            echo "Add it to your PATH, for example in $(profile):" >&2
            echo "  export PATH=\"$directory:\$PATH\"" >&2
            ;;
    esac
}

fail() {
    echo "occtoo: $1" >&2
    exit 1
}

check() {
    if command -v sha256sum > /dev/null; then
        sha256sum -c "$1" > /dev/null
    else
        shasum -a 256 -c "$1" > /dev/null
    fi
}

# The startup file of the user's shell.
profile() {
    case "${SHELL:-}" in
        */zsh) echo "~/.zshrc" ;;
        */bash) echo "~/.bashrc" ;;
        */fish) echo "~/.config/fish/config.fish (fish_add_path instead of export)" ;;
        *) echo "~/.profile" ;;
    esac
}

main
