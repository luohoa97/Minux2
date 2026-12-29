Keyboard layouts from
[xkeyboard-config](https://gitlab.freedesktop.org/xkeyboard-config/xkeyboard-config)
2.48, unchanged. `COPYING` has their licenses.

These are only the US and the German layout, with the files that those include. Its own
script made `rules/evdev`, from the source's top directory:

    PYTHONPATH=. python3 -m rules.generator rules --ruleset evdev --version v2 --compat \
        --output evdev rules/rules.in
