# Minux

A small x86-64 microkernel in Rust. It's at milestone 2 of 8: it boots, prints to the serial port, handles CPU exceptions and counts timer ticks.

## Run it

You need [rustup](https://rustup.rs), QEMU (`qemu-system-x86_64`), `xorriso`, `curl` and `tar`.

```sh
cargo xtask run    # boot in QEMU, serial output in your terminal (quit: Ctrl-A, X)
cargo xtask test   # boot once per test and check the output and exit code
cargo xtask build  # only build target/images/minux.iso
```

The first build downloads a pinned release of the [Limine](https://github.com/limine-bootloader/limine) bootloader and checks its SHA-256.

## Layout

| Path | Contents |
| --- | --- |
| `kernel/` | The kernel, for `x86_64-unknown-none` |
| `xtask/` | Build, image, run and test commands |

## License

[GPL-3.0-only](LICENSE)
