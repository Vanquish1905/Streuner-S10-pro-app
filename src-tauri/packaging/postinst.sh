#!/bin/sh
# Lets the logged-in user reach the deck right away, without a restart.
modprobe uinput 2>/dev/null || true
if command -v udevadm >/dev/null 2>&1; then
    udevadm control --reload 2>/dev/null || true
    udevadm trigger --subsystem-match=hidraw --subsystem-match=misc 2>/dev/null || true
fi
exit 0
