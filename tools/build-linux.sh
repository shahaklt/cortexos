#!/bin/sh
# Build cortexOS on Linux, the same way CI does, and package a .deb.
#
#   tools/build-linux.sh                 build + test + package dist/linux/cortexos.deb
#   tools/build-linux.sh --deps          first install build dependencies (apt, needs sudo)
#   tools/build-linux.sh --install       then install the .deb and start recording at sign-in
#   tools/build-linux.sh --no-test       skip cargo test
#   tools/build-linux.sh --docker        optional: build inside an ubuntu:26.04 container (only if
#                                        you already have Docker); the .deb lands in dist/linux
#
# The desktop needs Qt 6.7+ (Ubuntu 26.04, Debian 13+, Fedora 41+, Arch). On older distros use
# --docker to build, or the AppImage/Flatpak recipes in packaging/linux.
set -eu

repo=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
cd "$repo"
deps=0 install=0 test=1 docker=0
for arg in "$@"; do
    case "$arg" in
        --deps) deps=1 ;;
        --install) install=1 ;;
        --no-test) test=0 ;;
        --docker) docker=1 ;;
        -h|--help) sed -n '2,13p' "$0"; exit 0 ;;
        *) echo "Unknown option $arg" >&2; exit 2 ;;
    esac
done

if [ "$docker" = 1 ]; then
    # A clean ubuntu:26.04 container (the CI's base image). It builds a clone of the committed
    # tree, so your own target/ and desktop/build/ are never touched; only the .deb comes back.
    # Rust and its caches persist in the cortexos-cargo volume between runs.
    flags=""
    [ "$test" = 0 ] && flags="--no-test"
    mkdir -p dist/linux
    exec docker run --rm -v "$repo:/src:ro" -v "$repo/dist/linux:/out" -v cortexos-cargo:/root/.cargo ubuntu:26.04 sh -c "
        set -e
        apt-get update -qq
        DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends ca-certificates curl git >/dev/null
        git config --global --add safe.directory '*'
        git clone -q /src /build
        cd /build
        tools/build-linux.sh --deps $flags
        cp dist/linux/cortexos.deb /out/cortexos.deb
        echo 'Copied to dist/linux/cortexos.deb'"
fi

sudo=""
[ "$(id -u)" != 0 ] && sudo="sudo"

if [ "$deps" = 1 ]; then
    if command -v apt-get >/dev/null; then
        $sudo env DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
            ca-certificates curl git build-essential pkg-config file \
            qt6-base-dev qt6-base-private-dev qt6-declarative-dev qt6-declarative-private-dev qt6-webengine-dev \
            qt6-webchannel-dev qml6-module-qtquick qml6-module-qtquick-controls \
            qml6-module-qtquick-dialogs qml6-module-qtquick-layouts \
            qml6-module-qtquick-templates qml6-module-qtquick-window \
            qml6-module-qtwebchannel qml6-module-qtwebengine \
            libqt6sql6-sqlite libxcb1-dev dpkg-dev
    elif command -v dnf >/dev/null; then
        $sudo dnf install -y gcc gcc-c++ make git curl pkgconf-pkg-config \
            qt6-qtbase-devel qt6-qtbase-private-devel qt6-qtdeclarative-devel qt6-qtwebengine-devel \
            qt6-qtwebchannel-devel libxcb-devel rpm-build
    elif command -v pacman >/dev/null; then
        $sudo pacman -S --needed --noconfirm base-devel git curl qt6-base qt6-declarative qt6-webengine qt6-webchannel libxcb
    else
        echo "Install Qt 6.7+ (base, declarative, webengine, webchannel) and a C++ toolchain, then rerun without --deps." >&2
        exit 1
    fi
    if ! command -v cargo >/dev/null && [ ! -x "$HOME/.cargo/bin/cargo" ]; then
        curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
    fi
fi

[ -x "$HOME/.cargo/bin/cargo" ] && PATH="$HOME/.cargo/bin:$PATH"
command -v cargo >/dev/null || { echo "Rust is missing: rerun with --deps, or install it from https://rustup.rs" >&2; exit 1; }
qmake=$(command -v qmake6 || command -v qmake-qt6 || command -v qmake || true)
[ -n "$qmake" ] || { echo "qmake for Qt 6 is missing: rerun with --deps" >&2; exit 1; }

if [ "$test" = 1 ]; then
    cargo test --locked
fi
cargo build --locked --release
mkdir -p desktop/build
(cd desktop/build && "$qmake" ../cortexos-desktop.pro && make -j"$(nproc)")

mkdir -p dist/linux
if command -v dpkg-deb >/dev/null && command -v dpkg-shlibdeps >/dev/null; then
    packaging/linux/debian/build.sh dist/linux/cortexos.deb target/release/cortexos desktop/build/cortexos-desktop
    echo "Built dist/linux/cortexos.deb"
else
    echo "Not a Debian-based system: run target/release/cortexos and desktop/build/cortexos-desktop directly,"
    echo "or stage an install with packaging/linux/stage.sh."
fi

if [ "$install" = 1 ]; then
    [ -f dist/linux/cortexos.deb ] || { echo "--install needs the .deb (Debian/Ubuntu)" >&2; exit 1; }
    $sudo apt-get install -y ./dist/linux/cortexos.deb
    cortexos background install
    echo "Installed. Open it with: cortexos open"
fi
