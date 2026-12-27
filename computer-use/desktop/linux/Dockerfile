# A Linux desktop that needs no screen, no GPU and no rights on the computer. Built and started by start.sh.
ARG BASE=docker.io/library/alpine:3.23
FROM ${BASE} AS build
RUN apk add --no-cache build-base cargo libxkbcommon-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY core/Cargo.toml core/Cargo.toml
COPY desktop/driver/Cargo.toml desktop/driver/Cargo.toml
# The core is not part of the desktop, only its name in the list of parts is needed. What the driver uses is built first, so that a change of the driver is quick.
RUN mkdir core/src desktop/driver/src && touch core/src/lib.rs && echo "fn main() {}" | tee core/src/main.rs > desktop/driver/src/main.rs && cargo build --release --locked -p plan6-desktop
COPY desktop/driver/src desktop/driver/src
RUN touch desktop/driver/src/main.rs && cargo build --release --locked -p plan6-desktop && strip target/release/plan6-desktop

FROM ${BASE}
ARG APPS="firefox-esr thunar mousepad"
RUN apk add --no-cache bash xvfb xvfb-run xauth xkeyboard-config openbox dbus dbus-x11 at-spi2-core x11vnc xset xprop libxkbcommon font-noto font-noto-emoji adwaita-icon-theme tini pulseaudio pulseaudio-utils ffmpeg dunst ${APPS} && adduser -D -u 1000 owner && rm -f /usr/share/applications/x11vnc.desktop /usr/share/applications/*dunst*.desktop
COPY --from=build /src/target/release/plan6-desktop /usr/local/bin/plan6-desktop
COPY desktop/linux/inside/ /usr/local/bin/
# lists instead of icons in the file manager: apps can say what is in a list
COPY desktop/linux/thunar.xml /etc/xdg/xfce4/xfconf/xfce-perchannel-xml/thunar.xml
COPY desktop/linux/dunstrc /etc/xdg/dunst/dunstrc
COPY desktop/linux/firefox/ /tmp/firefox/
RUN for d in /usr/lib/firefox-esr /usr/lib/firefox; do if [ -d $d ]; then mkdir -p $d/distribution $d/browser/defaults/preferences; cp /tmp/firefox/policies.json $d/distribution/; cp /tmp/firefox/plan6.js $d/browser/defaults/preferences/; fi; done; rm -r /tmp/firefox
USER owner
WORKDIR /home/owner
ENV LANG=C.UTF-8 HOME=/home/owner
ENTRYPOINT ["/sbin/tini", "--", "plan6-desktop-start"]
