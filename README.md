# Minux

A small x86-64 microkernel in Rust. It's at milestone 6 of 8: it boots, runs ELF programs in userspace, each in its own address space, and lets them call each other through endpoints. A program that faults is killed, its callers get an error, and the kernel carries on.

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
| `abi/` | Syscall numbers and errors, shared by the kernel and programs |
| `kcore/` | Logic without asm, hardware access or `unsafe`, checked by Kani |
| `kernel/` | The kernel, for `x86_64-unknown-none` |
| `user/` | Userspace: the `rt` runtime library, two small demos (`hello` and `adder`), and two test programs (`probe` and `ipc`) |
| `xtask/` | Build, image, run and test commands |

## What Kani proves

Each proof starts from any valid state and shows that one operation is correct and leaves the state valid. So the property holds after any number of operations, for a table of the stated size.

| Property | Bound |
| --- | --- |
| An allocated frame was free, and can't be allocated again until it's freed | 16 frames |
| Only an allocated frame can be freed, and only that frame changes | 16 frames |
| Releasing boot memory never frees a frame in use | 16 frames |
| A handle only gives the capability stored under it, and only with the rights it holds | 4 handles |
| Adding a capability fills one empty handle and changes no other | 4 handles |
| A handle gives the right to call, receive, notify or wait only if the table holds that object with that right | 4 handles |
| A call only reaches a thread receiving on that endpoint, with the badge from the caller's capability | 3 threads, 2 endpoints |
| A reply only reaches the thread that called this server, and only once | 3 threads, 2 endpoints |
| Notification bits only reach a thread waiting for that notification, and none are lost | 3 threads, 2 notifications |
| When a server ends or an endpoint closes, no thread stays blocked on it | 3 threads, 2 endpoints |
| An accepted ELF segment lies in the user half and takes its data from inside the file | One program header, 8-byte file |

The proofs don't cover asm, page tables, hardware or how `kernel` uses `kcore`. The QEMU tests do.

## License

[GPL-3.0-only](LICENSE)
