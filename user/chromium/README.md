# Chromium

Chromium's real browser window, as a hatpak. Compiling it takes about 11 hours on 4 cores and 100 GB of disk, so GitHub can't do it, and `cargo xtask` doesn't either. Someone builds it as described here, and [a workflow](../../.github/workflows/chromium.yml) signs the result.

- `minux.patch`: what Minux changes in Chromium's source.
- `args.gn`: the settings of the build.
- `port/`: headers for what Chromium expects from Linux and Minux's C library doesn't have, and two `pkg-config` scripts.
- `about`, `chromium.needs`, `chromium.desktop`: what the hatpak says about itself, what it may use, and its entry in the menu.
- `package.sha256`: the build that gets signed.

## How it runs

- Everything is in one process, so there is **no wall between web sites**. A site that finds a bug in Chromium can read what the others know, such as cookies.
- V8 compiles JavaScript and WebAssembly to machine code. A thread can either write that code or run it, never both at once ([`<minux/jit.h>`](../libc/include/minux/jit.h), as on Apple's chips). On a Minux without that, V8 only interprets, and there's no WebAssembly.
- It draws with the graphics card, through ANGLE and Mesa, if the computer shares one and the user allows it. Otherwise the CPU draws.
- It plays sound, but can't record any.
- It's dark if the desktop is, when it starts.
- When its window closes, the process ends as soon as everything is saved, without cleaning up after itself.
- Minux has no swap, so it watches how much memory it can still get, and drops caches and tabs in time.
- Uploads and downloads go through Minux's file picker.

## Building it

The scripts and `args.gn` have the paths `/home/user/port` for the directory `port`, and `/tmp/cr` for the source. Change them to yours.

1. Get the [source](https://commondatastorage.googleapis.com/chromium-browser-official/chromium-159.0.8154.107-lite.tar.xz). Its Clang, Rust and libclang are in the bucket `chromium-browser-clang` on the same host, with their hashes in `DEPS`. Build GN from `tools/gn`. Then apply `minux.patch` with `patch -p1`.
2. Copy `port` to a place outside of this repository, and add there:
   - `sysroot/`: Minux's C and C++ libraries with their headers, and those of the libraries in `sysroot/lib/pkgconfig`, as `cargo xtask` makes them for Qt.
   - `lib/libglibc-names.a`, from `glibc-names.c`.
   - `lib/libunwind-alone.a`, only LLVM's unwinder from the C++ library.
   - `lib/libminux-opengl.a`, with `lib/minux-opengl.o` of `cargo xtask sysroot --libraries` in it (`ar rcs`): Mesa for programs with an OpenGL of their own.
   - in `include/`, links to your computer's `/usr/include/linux`, `asm` and `asm-generic`, except for files that are there already.
3. Put `args.gn` into the build directory, and run `gn gen DIRECTORY --root=SOURCE --root-target=//chrome:chrome`, then `ninja chrome` there.
4. After a change to a header of the C library, give it its old date if the change doesn't matter to Chromium. Otherwise everything compiles again.
5. After a change to the C library itself, delete `chrome` in the build directory: Ninja doesn't know that it has to link again.

## Publishing it

1. Give it a new version in `about`, such as `159.0.8154.107-2`.
2. `user/chromium/collect.sh SOURCE BUILD NEW_DIRECTORY` makes the archive and writes `package.sha256`.
3. Upload the archive to the release [`chromium`](../../../../releases/tag/chromium).
4. Merge `about` and `package.sha256` into `main`. The workflow checks the archive, signs it, puts the hatpak into the same release, and adds it to the list of [our hatpaks](../../README.md#our-own-hatpaks).
