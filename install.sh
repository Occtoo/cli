#!/bin/sh
# Installs the Occtoo CLI on macOS or Linux from its GitHub releases:
#
#   curl -fsSL https://get.occtoo.com | sh
#
# OCCTOO_VERSION picks a release, for example v0.1.0; the latest one by default.
# OCCTOO_INSTALL_DIR picks where `occtoo` goes; ~/.occtoo/bin by default.
# The folder is added to PATH in the startup file of your shell.

set -eu

# Everything happens in main, called on the last line, so a download that breaks off runs nothing.
main() {
    releases=https://github.com/Occtoo/cli/releases
    version=${OCCTOO_VERSION:-latest}
    directory=${OCCTOO_INSTALL_DIR:-$HOME/.occtoo/bin}

    if [ -t 2 ] && [ -z "${NO_COLOR:-}" ]; then
        bold=$(printf '\033[1m') dim=$(printf '\033[2m') green=$(printf '\033[32m')
        cyan=$(printf '\033[36m') reset=$(printf '\033[0m')
    else
        bold='' dim='' green='' cyan='' reset=''
    fi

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

    say ""
    say "✨ ${bold}Installing the Occtoo CLI${reset} ${dim}($version)${reset}"
    say ""
    curl -fsSL -o "$temporary/$archive" "$from/$archive" ||
        fail "could not download $from/$archive"
    curl -fsSL -o "$temporary/$archive.sha256" "$from/$archive.sha256" ||
        fail "could not download $from/$archive.sha256"
    step "Downloaded $archive"
    (cd "$temporary" && check "$archive.sha256") ||
        fail "the download does not match its checksum: try again"
    step "Checked it against its SHA-256"

    tar -xzf "$temporary/$archive" -C "$temporary" occtoo
    mkdir -p "$directory"
    mv "$temporary/occtoo" "$directory/occtoo"
    chmod +x "$directory/occtoo"
    step "Installed $("$directory/occtoo" --version) to $(short "$directory/occtoo")"

    case ":$PATH:" in
        *":$directory:"*) ready=yes ;;
        *)
            ready=no
            startup=$(startup_file)
            if grep -qsF "$directory" "$startup"; then
                step "$(short "$directory") is already on PATH in $(short "$startup")"
            else
                mkdir -p "$(dirname "$startup")"
                printf '\n# Occtoo CLI\n%s\n' "$(path_line)" >> "$startup"
                step "Added $(short "$directory") to PATH in $(short "$startup")"
            fi
            ;;
    esac

    say ""
    say "🎉 ${bold}Done!${reset}"
    if [ "$ready" = no ]; then
        say ""
        say "   Open a new terminal, or run this to use occtoo in this one:"
        say "     ${cyan}exec \$SHELL${reset}"
    fi
    say ""
    say "   Get started:"
    say "     ${cyan}occtoo auth login${reset}    ${dim}# sign in to your organization${reset}"
    say "     ${cyan}occtoo --help${reset}        ${dim}# see what it can do${reset}"
    say ""
    say "   📖 ${dim}https://docs.occtoo.com/cli/overview${reset}"
    say ""
}

say() {
    printf '%s\n' "$1" >&2
}

step() {
    say "   ${green}✓${reset} $1"
}

fail() {
    say "❌ occtoo: $1"
    exit 1
}

check() {
    if command -v sha256sum > /dev/null; then
        sha256sum -c "$1" > /dev/null
    else
        shasum -a 256 -c "$1" > /dev/null
    fi
}

# A path with the home folder written as ~.
short() {
    case "$1" in
        "$HOME"/*) printf '~%s' "${1#"$HOME"}" ;;
        *) printf '%s' "$1" ;;
    esac
}

# The file the user's shell reads when it starts.
startup_file() {
    case "${SHELL:-}" in
        */zsh) printf '%s' "${ZDOTDIR:-$HOME}/.zshrc" ;;
        */bash)
            case "$(uname -s)" in
                Darwin) printf '%s' "$HOME/.bash_profile" ;;
                *) printf '%s' "$HOME/.bashrc" ;;
            esac
            ;;
        */fish) printf '%s' "${XDG_CONFIG_HOME:-$HOME/.config}/fish/conf.d/occtoo.fish" ;;
        *) printf '%s' "$HOME/.profile" ;;
    esac
}

# The line that puts the install folder on PATH, in the language of the user's shell.
path_line() {
    case "${SHELL:-}" in
        */fish) printf 'fish_add_path "%s"' "$directory" ;;
        *) printf 'export PATH="%s:$PATH"' "$directory" ;;
    esac
}

main
