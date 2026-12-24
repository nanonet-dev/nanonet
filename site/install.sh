#!/bin/sh
# Install prebuilt nanonet release binaries on Linux.
#
# Usage:
#   curl -fsSL https://nanonet.dev/install.sh | sh
#
# Environment overrides:
#   NANONET_VERSION      Release tag to install (default: latest release)
#   NANONET_INSTALL_DIR  Directory to install the binary into
#                        (default: /usr/local/bin, using sudo if needed;
#                        ~/.local/bin if sudo is unavailable)

set -eu

REPO="nanonet-dev/nanonet"
SYSTEM_DIR="/usr/local/bin"

fail() {
    printf 'nanonet installer: %s\n' "$*" >&2
    exit 1
}

need() {
    command -v "$1" >/dev/null 2>&1 || fail "$1 is required"
}

need curl
need tar
need awk

case "$(uname -s)" in
    Linux) ;;
    *) fail "only Linux is supported (detected $(uname -s))" ;;
esac

case "$(uname -m)" in
    x86_64|amd64) ARCH="x86_64"; OLD_ARCH="x86_64" ;;
    aarch64|arm64) ARCH="arm64"; OLD_ARCH="aarch64" ;;
    *) fail "unsupported architecture: $(uname -m)" ;;
esac

if command -v sha256sum >/dev/null 2>&1; then
    hash_file() { sha256sum "$1" | awk '{print $1}'; }
elif command -v shasum >/dev/null 2>&1; then
    hash_file() { shasum -a 256 "$1" | awk '{print $1}'; }
else
    fail "sha256sum or shasum is required"
fi

resolve_version() {
    if [ -n "${NANONET_VERSION:-}" ]; then
        case "$NANONET_VERSION" in
            v*) printf '%s\n' "$NANONET_VERSION" ;;
            *) printf 'v%s\n' "$NANONET_VERSION" ;;
        esac
        return 0
    fi

    latest_url="$(curl -fsSL -o /dev/null -w '%{url_effective}' \
        "https://github.com/${REPO}/releases/latest")" || return 1
    tag="${latest_url##*/}"
    case "$tag" in
        v[0-9]*) printf '%s\n' "$tag" ;;
        *) return 1 ;;
    esac
}

TAG="$(resolve_version)" || fail "could not determine the latest release version"
BASE_URL="https://github.com/${REPO}/releases/download/${TAG}"

tmp="$(mktemp -d "${TMPDIR:-/tmp}/nanonet-install.XXXXXX")" || fail "could not create temporary directory"
trap 'rm -rf "$tmp"' 0
trap 'exit 1' HUP INT TERM

printf 'Downloading nanonet %s (%s)...\n' "$TAG" "$ARCH"
curl -fsSL --retry 3 -o "$tmp/SHA256SUMS" "$BASE_URL/SHA256SUMS" \
    || fail "could not download SHA256SUMS"

# Releases up to 0.1.5 named archives after the Rust target: 0.1.5 has a static
# build (musl), older ones only a glibc build (gnu).
expected=""
for platform in "linux-${ARCH}" "${OLD_ARCH}-unknown-linux-musl" "${OLD_ARCH}-unknown-linux-gnu"; do
    ASSET="nanonet-${TAG}-${platform}.tar.gz"
    expected="$(awk -v file="$ASSET" '
        {
            name = $2
            sub(/^\*/, "", name)
            sub(/^.*\//, "", name)
            if (name == file) { print $1; exit }
        }
    ' "$tmp/SHA256SUMS")"
    [ -z "$expected" ] || break
done
[ -n "$expected" ] || fail "$TAG has no prebuilt binary for $ARCH"

curl -fsSL --retry 3 -o "$tmp/$ASSET" "$BASE_URL/$ASSET" \
    || fail "could not download $ASSET"

actual="$(hash_file "$tmp/$ASSET")"
[ "$actual" = "$expected" ] || fail "checksum verification failed for $ASSET"

tar -xzf "$tmp/$ASSET" -C "$tmp" || fail "could not extract $ASSET"
[ -f "$tmp/nanonet" ] || fail "release archive did not contain a nanonet binary"

# Copy the binary into directory $1, optionally through the command in $2.
# stdin is detached because it may be the pipe this script is being read from;
# sudo prompts on the terminal directly.
place() {
    $2 mkdir -p "$1" </dev/null || return 1
    if command -v install >/dev/null 2>&1; then
        $2 install -m 0755 "$tmp/nanonet" "$1/nanonet" </dev/null
    else
        $2 cp "$tmp/nanonet" "$1/nanonet" </dev/null \
            && $2 chmod 0755 "$1/nanonet" </dev/null
    fi
}

if [ -n "${NANONET_INSTALL_DIR:-}" ]; then
    install_dir="$NANONET_INSTALL_DIR"
    place "$install_dir" "" || fail "could not install nanonet into $install_dir"
elif [ "$(id -u)" -eq 0 ] || [ -w "$SYSTEM_DIR" ]; then
    install_dir="$SYSTEM_DIR"
    place "$install_dir" "" || fail "could not install nanonet into $install_dir"
else
    install_dir="$SYSTEM_DIR"
    installed=""
    if command -v sudo >/dev/null 2>&1; then
        printf 'Installing to %s with sudo (you may be asked for your password)...\n' "$SYSTEM_DIR"
        if place "$install_dir" sudo; then
            installed=1
        fi
    fi
    if [ -z "$installed" ]; then
        [ -n "${HOME:-}" ] || fail "HOME is not set; set NANONET_INSTALL_DIR"
        install_dir="$HOME/.local/bin"
        printf 'Could not install to %s with sudo; using %s instead.\n' "$SYSTEM_DIR" "$install_dir"
        printf 'Plain "sudo nanonet" may not find it there; use the full path shown below.\n'
        place "$install_dir" "" || fail "could not install nanonet into $install_dir"
    fi
fi

if ! "$install_dir/nanonet" --version >/dev/null 2>&1; then
    fail "installed $install_dir/nanonet, but it failed to run on this system"
fi

printf 'Installed nanonet %s to %s/nanonet\n' "$TAG" "$install_dir"

case ":${PATH:-}:" in
    *":${install_dir}:"*) ;;
    *)
        printf '\n%s is not on your PATH. Add it to your shell profile:\n' "$install_dir"
        printf '  export PATH="%s:$PATH"\n' "$install_dir"
        ;;
esac

# Another copy earlier on PATH would run instead of the one just installed.
found="$(command -v nanonet 2>/dev/null || true)"
if [ -n "$found" ] && [ "$found" != "$install_dir/nanonet" ]; then
    printf '\nWarning: %s comes first on your PATH and will run instead of\n' "$found"
    printf '%s/nanonet. If you no longer need it, remove it:\n' "$install_dir"
    printf '  rm "%s"\n' "$found"
fi

if [ "$install_dir" = "$SYSTEM_DIR" ]; then
    root_cmd="sudo nanonet"
else
    root_cmd="sudo \"$install_dir/nanonet\""
fi

printf '\nNext steps:\n'
printf '  nanonet doctor\n'
printf '  nanonet validate topology.yaml\n'
printf '  %s up topology.yaml\n' "$root_cmd"
printf '  nanonet --rootless up topology.yaml    # if user namespaces are enabled\n'
