FROM node:24.14.0-bookworm-slim@sha256:d8e448a56fc63242f70026718378bd4b00f8c82e78d20eefb199224a4d8e33d8 AS node
FROM rust:1.100.1-bookworm@sha256:ee8a3230f0354f37138a93947f3e75893448215e160623e125340aa2da114b1d AS build
COPY --from=node /usr/local/bin/node /usr/local/bin/node
COPY --from=node /usr/local/lib/node_modules/npm /usr/local/lib/node_modules/npm
RUN ln -s ../lib/node_modules/npm/bin/npm-cli.js /usr/local/bin/npm && \
    apt-get update && apt-get install -y --no-install-recommends libwebkit2gtk-4.1-dev libusb-1.0-0-dev librsvg2-dev libssl-dev patchelf file
WORKDIR /src
COPY Cargo.* ./
COPY acquisition acquisition
COPY analysis analysis
COPY cli cli
COPY device device
COPY instrument instrument
COPY recording recording
COPY session session
COPY gui gui
ENV CARGO_BUILD_JOBS=3
# Provision locked registries without running package scripts online.
RUN cargo fetch --locked --target "$(rustc -vV | sed -n 's/host: //p')" && \
    cd gui && npm ci --include=optional --ignore-scripts --no-audit --no-fund
RUN --network=none cd gui && npm ci --offline --include=optional --no-audit --no-fund && \
    npm run tauri -- build --ci --no-sign --no-binary-patching -f desktop-harness -b deb \
        --config '{"bundle":{"linux":{"deb":{"depends":["libusb-1.0-0","zenity"]}}}}' -- --locked --offline
RUN --network=none set -eu; \
    mkdir /proof; set -- target/release/bundle/deb/*.deb; test "$#" = 1; \
    dpkg-deb -f "$1" Depends > /proof/depends; grep -qw zenity /proof/depends; \
    dpkg-deb -x "$1" /payload; cmp target/release/isds-desktop /payload/usr/bin/isds-desktop; \
    grep -aq 'Device disabled in offline test build' /payload/usr/bin/isds-desktop; \
    sha256sum "$1" Cargo.lock gui/package-lock.json gui/dist/assets/* > /proof/build.sha256; \
    cargo tree --locked --offline -p isds-desktop -F desktop-harness -e features > /proof/features; \
    (rustc -V; cargo -V; node -v; npm -v; file /payload/usr/bin/isds-desktop; dpkg-query -W) > /proof/builder; \
    cd /payload; find usr -type f -exec sha256sum '{}' + > /proof/payload.sha256

FROM debian:bookworm-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c
RUN apt-get update && apt-get install -y --no-install-recommends \
    libwebkit2gtk-4.1-0 libusb-1.0-0 libgtk-3-0 bubblewrap xdg-dbus-proxy \
    xvfb xauth dbus-x11 fontconfig fonts-dejavu-core zenity at-spi2-core libatk-adaptor \
    python3-gi python3-pyatspi python3-xlib python3-pil gir1.2-webkit2-4.1 && \
    rm -rf /var/lib/apt/lists/* && useradd -u 10001 -m -s /usr/sbin/nologin runner
COPY --from=build /payload/ /
COPY --from=build /proof /proof
RUN dpkg-query -W > /proof/runtime && sha256sum -c /proof/payload.sha256 && \
    ldd /usr/bin/isds-desktop > /proof/libraries && ! grep 'not found' /proof/libraries
WORKDIR /opt
COPY harness /opt/harness
USER 10001:10001
ENV LANG=C.UTF-8 HOME=/home/runner WEBKIT_FORCE_SANDBOX=1 GDK_BACKEND=x11 GDK_SCALE=1
ENTRYPOINT ["sh","harness/container/session.sh"]
