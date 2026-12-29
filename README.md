# Minux

A small x86-64 microkernel in Rust. It's at milestone 3 of 8: it boots, prints to the serial port, handles CPU exceptions, runs on its own page tables and switches between kernel threads.

## Run it

You need [rustup](https://rustup.rs), QEMU (`qemu-system-x86_64`), `xorriso`, `curl` and `tar`.

```sh
cargo xtask run    # boot in QEMU, serial output in your terminal (quit: Ctrl-A, X)
cargo xtask test   # boot once per test and check the output and exit code
cargo xtask verify # run the Kani proofs
cargo xtask build  # only build target/images/minux.iso
```

`verify` also needs [Kani](https://model-checking.github.io/kani/install-guide.html) 0.69.

The first build downloads a pinned release of the [Limine](https://github.com/limine-bootloader/limine) bootloader and checks its SHA-256.

## Layout

| Path | Contents |
| --- | --- |
| `kcore/` | Logic without asm, hardware access or `unsafe`, checked by Kani |
| `kernel/` | The kernel, for `x86_64-unknown-none` |
| `xtask/` | Build, image, run and test commands |

## What Kani proves

Each proof starts from any valid state and shows that one operation is correct and leaves the state valid. So the property holds after any number of operations, for a table of the stated size.

| Property | Bound |
| --- | --- |
| An allocated frame was free, and can't be allocated again until it's freed | 16 frames |
| Only an allocated frame can be freed, and only that frame changes | 16 frames |
| Releasing boot memory never frees a frame in use | 16 frames |

The proofs don't cover asm, page tables, hardware or how `kernel` uses `kcore`. The QEMU tests do.

## License

[GPL-3.0-only](LICENSE)
