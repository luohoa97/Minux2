# Minux

[![Desktops](https://github.com/luohoa97/Minux2/actions/workflows/desktops.yml/badge.svg?branch=main)](https://github.com/luohoa97/Minux2/actions/workflows/desktops.yml)

A small x86-64 microkernel in Rust, with windows, [fish](https://fishshell.com) as the shell, and Snake. It has only ever run in QEMU. The kernel handles threads, address spaces, capabilities and IPC. Everything else runs in userspace, each program in its own address space: init starts the other programs and restarts those that crash or stop answering, a name server connects them, drivers run the keyboard, the mouse, the disk, the network card and the second serial port, and [Weston](https://gitlab.freedesktop.org/wayland/weston) gives programs windows, which they ask for with the Wayland protocol. There is also a service written in [Blood](https://github.com/anomalyco/blood).

Programs can only use what they hold a capability for. That includes memory, I/O ports, other programs and the kernel log.

## Run it

You need [rustup](https://rustup.rs), QEMU (`qemu-system-x86_64`), `xorriso`, `curl`, `tar` with `xz`, `git`, and `cc` to link programs for your own computer. All C and C++ code for Minux is compiled by one fixed version of Clang, which the first build downloads into `target/` (about 80 MB). It's for x86-64 Linux. Elsewhere, or to try another version, set `MINUX_LLVM` to a directory with LLVM's `bin/clang`, `bin/llvm-ar` and `bin/ld.lld`, and with libc++ for labwc. With `swtpm`, Minux also gets [a TPM](#the-tpm).

```sh
cargo xtask run    # boot in a QEMU window, with the kernel log in your terminal
cargo xtask run --gpu # programs can draw on your GPU, see below
cargo xtask run lxqt # with LXQt instead of Weston, see below
cargo xtask run kde # with KDE's Plasma and Dolphin, see below
cargo xtask run kde --no-build # never compiles KDE: with the last finished build of it, and everything else from here
cargo xtask run kde --with ~/Downloads/program --memory 8 # adds a finished program, from a directory with `bin` and `share` as in a hatpak, and gives Minux 8 GB instead of 4
cargo xtask run gtk  # LXQt with programs from GNOME, see below
cargo xtask run labwc # with only the compositor of LXQt
cargo xtask run easton # with our own small compositor instead of Weston
cargo xtask run console # without windows: the shell has the whole screen
cargo xtask run headless # without a screen: the shell is in your terminal
cargo xtask run blood # with the Blood service instead (x86-64 Linux only)
cargo xtask run qt # with a window from Qt to try, see below
cargo xtask test   # boot once per test and check the output and exit code (needs Blood too)
cargo xtask verify # run the Kani proofs (takes several minutes)
cargo xtask build  # only build target/images/minux.img
cargo xtask run kde --installed # start what is on the disk, without building anything
cargo xtask base   # make the container images that distros start from, see below
cargo xtask sysroot # make what compilers need to build C programs for Minux, see below
cargo xtask toolchain # the same for programs in Rust
cargo xtask test snake # only the tests with this in their name
```

`cargo xtask --help` lists all of this, and `cargo xtask run --help` what `run` can start. For completions in fish, also of the names of all tests, run this once, and again when there is something new:

```fish
cargo xtask completions >~/.config/fish/conf.d/minux.fish
```

To add an option to `cargo xtask`, add a field to the types in `xtask/src/cli.rs`. The help, the errors and the completions come from those.

`run` gives Minux 2 GB of memory and four CPUs, or as many as your computer has if that's fewer, and boots into fish in a window. Type `snake` to play, or [install Doom](#doom), or `ls /usr/bin` for what else there is. Drag windows by their title bars, click on one or press Alt-Tab to bring it to the front, and close it with the x. The pointer in Minux follows yours, so QEMU doesn't need to capture the mouse. Programs get your computer's time zone in the environment variable `TZ`, unless `/etc/localtime` is missing. Without a graphical session there is no window, only the log, so use `run headless` there. It's the same shell on the second serial port, and Snake works in it too. To quit QEMU, press Ctrl-A and then X. If your user can open `/dev/kvm`, Minux runs directly on your CPU. Otherwise QEMU emulates one, which is slower.

`run` also connects Minux to the internet, through QEMU. Try `ping example.com`, `curl https://example.com/` or `netsurf example.com` in the shell. A program can only reach the hosts that you type after its name, because the shell hands it nothing else. `curl` and `wget` can also reach the same host with or without `www.` in front, because many web sites send it there, but they can't follow a link to any other. The browser, `netsurf`, can reach every public computer, but none in your own network. Each program's file of needs says whether it gets that. With `https://`, the server must prove that it's the right one. Minux trusts the certificates that Mozilla trusts, in `/usr/share/certificates/`, and those that a system adds in `/etc/certificates/`. The date for that comes from the computer's own clock, and the random numbers from the CPU: on one without `rdrand`, `https://` fails. Tests use a tiny fake internet from `xtask/internet/` instead, and need QEMU 7.2 or newer for it. One test builds a C program, for which it needs `make`. The test of Qt needs a C++ compiler for your own computer, such as `g++`, and `pkgconf` or `pkg-config`, and builds all of Qt the first time, which takes about ten minutes. So `cargo xtask test` leaves it out until Qt was built once, by `cargo xtask test qt` or `cargo xtask run qt`. The second one boots Minux with that window: type `qt-test` in the terminal.

`verify` also needs [Kani](https://model-checking.github.io/kani/install-guide.html) 0.69. GitHub runs it too, for every pull request and every change to `main` that touches `kcore/`, `elf/` or `abi/`.

The first build downloads a pinned release of the [Limine](https://github.com/limine-bootloader/limine) bootloader and checks its SHA-256. `run`, `build` and `test` do the same with fish 4.10.0, about 3 MB, which takes about a minute to compile the first time. `run blood` and `test` do so with Blood 0.0.26, a download of about 140 MB. Blood keeps its cache in `~/.cache/blood`.

### Finished builds

KDE, LXQt with its programs, and GTK take an hour or more to compile, so GitHub does that after each change to `main` that needs it. `cargo xtask` downloads the build that fits your sources exactly, checks its signature with the key in `xtask/prebuilt.pub`, and links the programs with the C library that you have here. That takes a minute or so, and no C++ compiler. A change in the kernel, or in the code of the C library, needs no other build. Neither does something new in the C library's headers, as long as all that was there before stays as it was: then you get the last finished build. If there is none, for example because you changed one of the programs or their headers, or because GitHub is [still working on it](https://github.com/luohoa97/Minux2/actions/workflows/prebuilt.yml), it says so and compiles here.

- `env MINUX_COMPILE=1 cargo xtask run kde` always compiles here. So does `MINUX_LLVM`, because another compiler makes other programs. With `MINUX_COMPILE=never`, it's an error if there is no finished build.
- GitHub also [boots Weston, LXQt and KDE once](https://github.com/luohoa97/Minux2/actions/workflows/desktops.yml) after each merge. Nothing waits for that. If one fails, its page has the end of the output, and a picture of the screen to download.
- The builds are in the release [prebuilt](https://github.com/luohoa97/Minux2/releases/tag/prebuilt), the newest 15 of each. What they were made from is in [prebuilt-sources](https://github.com/luohoa97/Minux2/releases/tag/prebuilt-sources), and each archive names its sources in `SOURCES` and the commit here in `COMMIT`.
- `xtask/src/prebuilt.rs` says what counts as a source. Whoever makes a build depend on another directory adds it there.
- Pull requests never make builds. The private key is a secret of the environment `prebuilt`, which only gives it to `main`, and nothing gets compiled where it is.

## Layout

| Path | Contents |
| --- | --- |
| `abi/` | Syscall numbers and errors, shared by the kernel and programs |
| `elf/` | Reads program files, for the kernel and for programs that start others. Checked by Kani too |
| `kcore/` | Logic without asm, hardware access or `unsafe`, checked by Kani |
| `kernel/` | The kernel, for `x86_64-unknown-none` |
| `wayland/` | The Wayland message format and numbers, for any compositor or client |
| `user/rt/` | Runtime library for programs: syscalls, the program loader, and how to talk to the services |
| `user/init/` | The first program. Its service list in `src/services.rs` says what runs and what each program may use. `list/` reads one from a file, and `acpi/` finds out how to turn the computer off |
| `user/names/`, `user/serial/` | The name server and the serial driver, which can be the shell's terminal too |
| `user/easton/` | The compositor. Its rules for windows, input and drawing are in `core/`, with unit tests that run on your computer |
| `user/terminal/` | The terminal: draws text in a window or on the whole screen, and takes the keys for the shell and its programs. What escape codes do is in `user/rt/vt/`, with unit tests that run on your computer |
| `user/window/` | A library for programs that run in a window |
| `user/files/` | The file service. Its rules are in `core/`, with unit tests that run on your computer, and `protocol/` has the numbers that programs send |
| `user/ext2/` | The ext2 file system, with ext3's journal, and with unit tests that run on your computer. The build uses it too, to make disks |
| `user/homes/`, `user/luks/`, `user/aesni/` | Encrypted homes: an ext2 file system in a container, the container in the format LUKS2, and AES with the CPU's own instructions, which is code from Mbed TLS. With unit tests that run on your computer, some of them against `cryptsetup` and `e2fsck` if it has those |
| `user/store/` | Keeps the files of `/usr` and checks them against their hashes, with unit tests that run on your computer. The build uses it too |
| `user/signed/` | Decides which signed versions, programs and repositories a computer takes, with unit tests that run on your computer |
| `user/system/` | The command [`system`](#updating-from-inside), which gets new versions of the whole system. What is on the disk that Minux starts from is in `core/`, and what is in a container image in `image/`, both with unit tests that run on your computer. The build uses them too |
| `user/updates/` | The service that checks those versions and puts them on the disk. Nothing else may change the boot menu |
| `user/hatpak/` | The command [`hatpak`](#hatpaks), which installs programs. What the files and repositories look like is in `core/`, with unit tests that run on your computer |
| `user/shani/` | SHA-256 with the CPU's own instructions, for the checks of `/usr` |
| `user/disk/`, `user/virtio/` | The driver for the disk, and what drivers for virtual devices have in common |
| `user/tpm/` | The driver for the TPM, which keeps secrets for encrypted homes. What it says to the chip is in `core/`, with unit tests that run on your computer against `swtpm` |
| `user/netcard/` | The driver for the network card, which only moves packets |
| `user/net/` | The network service, with [smoltcp](https://github.com/smoltcp-rs/smoltcp) 0.14 for the protocols. Who may reach what is decided in `core/`, with unit tests that run on your computer against the fake internet, and `protocol/` has the numbers that programs send. All programs together can have 252 connections, one program 200. Their memory comes from the shared pool, three connections at a time, and goes back when nobody needs it, so a system with its own list of services needs the lines for `net` from `xtask/services/kde` |
| `user/soundcard/` | The driver for the sound card, which only plays. It never asks the card to record |
| `user/sound/` | The sound service, which adds up what several programs play. That part is in `core/`, with unit tests that run on your computer |
| `user/accounts/` | The service that knows the users and checks their passwords. Its rules and its file are in `core/`, with unit tests that run on your computer, and `protocol/` has the numbers that programs send |
| `user/login/`, `user/leave/`, `user/user/` | The login screen, the window behind the button to log out, and the commands `user` and `logout` |
| `user/ask-permission/` | The [question](#permissions) whether a downloaded program may use the internet or a directory of yours, only the drawing. `protocol/` is how it gets in front of everything, and `shared/` the blur for both compositors |
| `user/give-permission/` | The service `permissions`, which decides what to ask, keeps the answers and hands over what you allowed. What the question says and how answers are kept is in `core/`, with unit tests that run on your computer |
| `user/permissions/` | The command `permissions`, which shows the answers and forgets them |
| `user/picker/` | The file picker, which asks the user what to open or where to save, and hands the program that one file. What doesn't need a window is in `core/`, with unit tests that run on your computer |
| `user/portal/` | Answers programs that ask for files over D-Bus, as they do on Linux, with the file picker |
| `image/` | The files that Minux starts with |
| `sysroot/`, `examples/c/` | Settings for compilers that build C programs for Minux, and a small program to start from |
| `recipes/` | How to build more programs, each on its own, for any distro. [Its README](recipes/README.md) says how to add one. `xtask/src/recipes.rs` builds them |
| `examples/rust/` | A small program in Rust, to start your own from. `xtask/src/toolchain.rs` has the target |
| `examples/distro/` | A small distro, to start your own from |
| `user/keyboard/` | The driver for a PS/2 keyboard and mouse, and for QEMU's absolute mouse |
| `user/gpu/` | The driver for the screen of Weston and labwc. It uses virtio-gpu, the graphics card of virtual machines, or else the picture that the bootloader set up. It also passes on the 3D commands of programs |
| `user/gpu-test/` | A cube that your computer's GPU draws, or the reason why it can't |
| `user/mesa/`, `user/libdrm/` | [Mesa](https://mesa3d.org) 26.2.8, for OpenGL ES, EGL and GBM on that GPU, with only its virgl driver, and [libdrm](https://dri.freedesktop.org) 2.4.134, which it needs |
| `user/weston-simple-egl/` | A triangle that turns, which comes with Weston. It draws with OpenGL ES |
| `user/display/` | The driver for the screen without windows (text and rectangles) |
| `user/commands/` | What someone can type after our own commands. One struct for each makes its `--help`, its errors and its completions in fish |
| `user/hang/`, `user/printenv/`, `user/ping/`, `user/sudo/` | Hangs, to try Ctrl-C in the shell on, prints the environment variables, asks other computers to answer, and asks who you think you are |
| `user/fish/` | What changes in fish, and what it needs. The build downloads the rest |
| `user/snake/` | Snake, which gets only a way to open windows, or the shell's terminal. Its rules are in `game/`, with unit tests that run on your computer |
| `user/toybox/` | `ls`, `cat`, `grep`, `sort`, `sed`, `kill`, `wget` and about 50 more commands, from [toybox](https://landley.net/toybox/) 0.8.15. What is in `source/` is unchanged, and `import.sh` brings a newer version or more commands |
| `user/memory/` | Has all memory that no service has for itself, and gives it to programs while they run. Who has what is in `core/`, with unit tests that run on your computer |
| `user/adder/`, `user/demo/`, `user/home-demo/` | A tiny service, a client of all the services, and one for encrypted homes |
| `user/greeter/` | A service whose logic is in Blood (`blood/main.blood`), with a Rust half that receives the calls |
| `user/doom/` | Doom, from [doomgeneric](https://github.com/ozkl/doomgeneric). The game in `source/` is unchanged, `music/` is from [Chocolate Doom](https://www.chocolate-doom.org), and `src/` gives it a window, keys, sound and a clock. It becomes a [hatpak](#our-own-hatpaks), and is in no image |
| `user/libc/` | The C library, on top of Minux. It has most of what C11 and POSIX ask for, except what Minux has nothing for, such as `fork`, users and links. Programs can read what someone types in a terminal, a line at a time or each key as it comes. They can start other programs with `posix_spawn`, if they were handed the directory `/usr/bin`, and connect them with pipes. A program that starts another one hands it only what its file in `/usr/share/needs` asks for, out of what it has itself, and one without such a file gets only the terminal and some memory. A program can have several threads if it starts with a first thread that looks after them, as `src/threads.rs` explains. What doesn't touch the system, such as `math.h`, `printf`, `scanf`, regular expressions, UTF-8 and dates, comes from musl. A compositor in C can listen for other programs, if init gave it an endpoint, and programs in C can connect to the compositor they were given. Programs with a network grant can open TCP streams to other computers and look up names. Other sockets only connect a program to itself. Paths lead to the directories that the program was handed, and everything else is only in its own memory. |
| `user/libc-archive/` | The same library as `libc.a`, for programs that aren't built here, with what runs before `main` |
| `user/cxx/` | The C++ library for programs that aren't built here: libc++, libc++abi and libunwind from [LLVM](https://libcxx.llvm.org) 20.1.8, with exceptions, threads and files. What is in `source/` is unchanged, and `import.sh` brings a newer version. `cargo xtask sysroot` compiles it with Clang |
| `user/bus/` | The [bus](#the-bus), where the programs of a desktop talk to each other with D-Bus. The rules are in `core/`, with unit tests that run on your computer |
| `user/dbus/` | libdbus 1.16.4, with which C programs and Qt use it |
| `user/sessiond/` | [Sessiond](#power-buttons-of-desktops), which answers what desktops ask systemd-logind. What it says is in `core/`, with unit tests that run on your computer |
| `user/launcher/` | Starts programs for panels and menus, as often as someone clicks. Whoever asks only says a name, and can hand over one file with it, say in which directory the program starts, or say which directory it should show. That last one only works for programs that have the directory anyway, such as Dolphin. It gets nothing of what the program may do. That is up to its file of needs. So programs with windows don't have to be services in init's list |
| `user/qt/` | What changes in [Qt](https://www.qt.io) 6.11.2, and a program that tests it. `cargo xtask test qt` downloads the rest, about 65 MB, and builds it with windows and widgets, drawn without a graphics card. Our C libraries, from fonts to Wayland, go into its sysroot as ordinary ones |
| `user/lxqt/` | [LXQt](https://lxqt-project.org) 2.5.0: its panel, settings, notifications, file manager and runner, and the libraries for them, in `source/` without a change. `minux.patch` has our changes, which the build makes in a copy, `glue/` what stands in for things that Minux doesn't have, and `files/` our settings, icons and wallpaper. `import.sh` says where all of it is from |
| `user/kde/` | What changes in [KDE](https://kde.org)'s packages, which get downloaded, and what builds them as programs of one file. `patches/` has our changes, `glue/` what stands in for things that Minux doesn't have, `tools/` the programs that run on your computer during the build, and `files/` our settings. The list of packages is `xtask/src/kde/packages.rs` |
| `user/nogl/` | Stands in for OpenGL in programs with Qt, and says that there is no graphics card. Then they draw on the CPU |
| `user/gtk/` | What changes in [GTK](https://www.gtk.org) 4.24.1 and the libraries from GNOME around it, in `patches/`, what stands in for programs that a computer may not have, in `host/`, and what each program needs. `xtask/src/gtk.rs` lists all packages |
| `user/programs/` | The [everyday programs](#everyday-programs), which are hatpaks. Others wrote them, and `xtask/src/programs.rs` says where the releases are. Here is only what we change in one, in `minux.patch`, and what it may use, in its `.needs` file. Only the window that installs [hatpaks](#hatpaks), in `install-hatpak/`, is ours |
| `user/mbedtls/` | [Mbed TLS](https://www.trustedfirmware.org/projects/mbed-tls/) 4.1.1 for encrypted connections, with a small part of the interface of [libtls](https://man.openbsd.org/tls_init.3) on top. `wget` needs it. What is in `source/` is unchanged, and `import.sh` brings a newer version. This one gets security fixes until March 2029 |
| `user/curl/` | [curl](https://curl.se) 8.24.0, only for `http://` and `https://`: the library, which NetSurf needs, and the command. What is in `source/` is unchanged, and `import.sh` brings a newer version |
| `user/liblzma/` | [liblzma](https://tukaani.org/xz/) 5.8.5 from XZ Utils, for `.xz` files. What is in `source/` is unchanged, and `import.sh` brings a newer version |
| `user/libarchive/` | [libarchive](https://libarchive.org) 3.8.9, which reads and writes archives. `user/bsdtar/` and `user/bsdunzip/` are its commands `tar` and `unzip`. What is in `source/` is unchanged, and `import.sh` brings a newer version |
| `user/nano/`, `user/ncurses/` | [nano](https://www.nano-editor.org) 9.4, the editor, and [ncurses](https://invisible-island.net/ncurses/) 6.6, which it draws with. What is in `source/` is unchanged, `generated/` has what their own scripts find out about Minux, and `import.sh` brings a newer version. The colors for languages are in `image/usr/share/nano/` |
| `user/procps/` | [procps](https://gitlab.com/procps-ng/procps) 4.0.8: `ps`, `top`, `pgrep`, `pkill`, `free` and `uptime`. What is in `source/` is unchanged, `generated/` has what its own script finds out about Minux, and `import.sh` brings a newer version. The [`/proc`](#the-shell-and-its-limits) that it reads is made in `user/libc/src/proc.rs` |
| `user/tree/` | [tree](https://github.com/Old-Man-Programmer/tree) 2.3.2, which prints directories as a tree. What is in `source/` is unchanged, and `import.sh` brings a newer version |
| `user/fastfetch/` | [fastfetch](https://github.com/fastfetch-cli/fastfetch) 2.73.1, which shows a logo and what there is to know about the computer. What is in `source/` is unchanged, `generated/` has what its own build makes, and `import.sh` brings a newer version. `glue/` has Minux's answers |
| `user/netsurf/` | [NetSurf](https://www.netsurf-browser.org), the browser, with the libraries it comes with. What is in `source/` is unchanged, `generated/` has what their build makes, and `import.sh` brings a newer version. `glue/` gives it a window |
| `user/pixman/` | [Pixman](https://www.pixman.org) 0.46.4, which draws pictures onto each other. Weston needs it |
| `user/cairo/` | [Cairo](https://www.cairographics.org) 1.18.4, which draws lines, shapes and text. Weston's panel and background need it |
| `user/zlib/`, `user/libpng/` | [zlib](https://zlib.net) 1.3.1 and [libpng](http://www.libpng.org/pub/png/libpng.html) 1.6.57, for PNG pictures. Cairo and NetSurf need them |
| `user/libjpeg/` | [libjpeg-turbo](https://libjpeg-turbo.org) 3.2.2, for JPEG pictures, without its assembly. NetSurf needs it. What is in `source/` is unchanged, and `import.sh` brings a newer version |
| `user/freetype/`, `user/fontconfig/`, `user/expat/` | [FreeType](https://freetype.org) 2.15.0, which draws the characters of font files, and [fontconfig](https://www.freedesktop.org/wiki/Software/fontconfig/) 2.17.1, which finds the file for a name such as `monospace`. It reads its settings with [Expat](https://libexpat.github.io) 2.11.0. Cairo needs them |
| `user/harfbuzz/` | [HarfBuzz](https://harfbuzz.github.io) 12.3.2, which picks and places the letters of a text. Pango and Qt need it. It's written in C++, but needs no C++ library |
| `user/weston-settings/` | Finds Weston's settings, or the first ones if those are bad |
| `user/weston-toolkit/`, `user/weston-panel/`, `user/weston-terminal/` | What Weston's own programs share, the one that draws the panel and the background, and the terminal. Their code is in `user/weston/source/` |
| `user/xkbcommon/` | [libxkbcommon](https://xkbcommon.org) 1.13.1, which knows keyboard layouts, with some of those in `data/`. For Weston too |
| `user/libwayland/` | [libwayland](https://wayland.freedesktop.org) 1.26.0, for compositors and windows written in C. For Weston too. Easton and the Rust programs use `wayland/` |
| `user/weston/` | [Weston](https://gitlab.freedesktop.org/wayland/weston) 16.0.2, the reference compositor for Wayland that shows the desktop. The code in `source/` is unchanged, and `src/` has its backend for the screen, the keyboard and the mouse |
| `user/build-c/` | Compiles C code for Minux, for build scripts. Needs `cc` and `ar` |
| `user/labwc/`, `user/wlroots/` | [labwc](https://labwc.github.io) 0.20.3, the compositor that LXQt will run on, and [wlroots](https://gitlab.freedesktop.org/wlroots/wlroots) 0.20.2, which does most of its work. `user/wlroots/src/` has the backend for the screen, the keyboard and the mouse, and `user/labwc/src/` decides what each program may do |
| `user/glib/`, `user/pango/`, `user/fribidi/`, `user/libxml2/` | [GLib](https://docs.gtk.org/glib/) 2.90.3 with GObject, [Pango](https://www.gtk.org/docs/architecture/pango) 1.58.3, which lays out text in any language, [FriBidi](https://github.com/fribidi/fribidi) 1.0.16 for text from right to left, and [libxml2](https://gitlab.gnome.org/GNOME/libxml2) 2.15.4. labwc needs them |
| `user/ctests/` | Tests the C library, Pixman, Cairo, libxkbcommon and libwayland, with tests written in C |
| `user/tests/` | Runs instead of init to test the kernel, with help from `probe` and `ipc` |
| `xtask/` | Build, image, run and test commands, and the fake internet for tests |

## CPUs

`cargo xtask run --cores 2` gives Minux two CPUs. It uses up to 16 and leaves the rest off. `--cores 1` helps to find out whether a bug has to do with several CPUs. Tests have one CPU if they check a single part, and four if they boot what people get. `cargo xtask test --cores 4` gives four to all of them, except for the `stress` tests, which always have one, two and four.

Programs run on all CPUs at once, but the kernel runs on one at a time. A CPU takes the kernel's only lock when a program makes a syscall or an interrupt arrives, and gives it back when it returns to a program or has nothing to do. When memory is taken from a program, the kernel first makes every CPU that runs the program forget it, and when a program is killed while it runs, its CPU drops it before its memory is used again.

How long a message takes doesn't depend on how many threads there are: every endpoint and notification has its own queue of those that wait there, and the first in it is served first. There can be 2048 threads in the whole system.

To see how much time goes into the kernel's lock, start Minux with `MINUX_OPTIONS=lock-times cargo xtask run kde`. Every ten seconds, the kernel then prints how busy the CPUs were, for how much of the time one of them had the lock, and how much of their work was waiting for it.

The first CPU handles the interrupts of all devices. A program with a single thread doesn't get faster with more CPUs.

If more threads want a CPU than there are, the one that got the least time so far is next. So programs that use all they can get end up with the same share, as a thread that starts others passes on the time it used. A thread that wakes up takes the CPU of one that has worked for longer, right away. That's what keeps the mouse, typing and windows quick while other programs are busy, and the kernel doesn't need to know which programs those are. If a thread sleeps for long, that doesn't earn it more than about 20 ms of this.

Services can be more urgent than others: `background`, `normal`, `high` or `highest`, by a line `urgency` in init's service list. Each has four times the share of the one before. That only matters when there isn't enough time for everyone, and even then everyone gets some. In Minux's own lists, the drivers for input and sound and the sound service have `highest`, and the compositor and the screen's driver `high`. All else is `normal`. Any program can make its own threads less urgent, for good. Making one more urgent needs a capability, which only init has. A service that answers a call is as urgent as whoever waits for that, and the time counts for both, so programs can't use services to get more. A program with many threads still gets more than one with a single thread.

The kernel counts how long CPUs work for each program, over all its threads. A program can always ask that about itself. For another one it needs a capability to one of its threads, which only the program that started it has. In fish, `time` shows it. The kernel's own work isn't told apart, so all of it counts as "usr" and "sys" is always 0. If a program starts others itself, their time is only known to that program.

## What Kani proves

Each proof starts from any valid state and shows that one operation is correct and leaves the state valid. So the property holds after any number of operations, for a table of the stated size.

| Property | Bound |
| --- | --- |
| An allocated frame was free, and can't be allocated again until it's freed | 16 frames |
| Only an allocated frame can be freed, and only that frame changes | 16 frames |
| Releasing boot memory never frees a frame in use | 16 frames |
| A handle only gives the capability stored under it, and only with the rights it holds | 4 handles |
| Adding or removing a capability changes one handle and no other | 4 handles |
| A copy names the same object, has no right the original lacks, and can't replace a badge | One capability, any values |
| A narrowed capability covers no port or interrupt the original didn't | One capability, any values |
| Making an object only takes unused frames from its own region | 8 frames |
| Resetting a region destroys exactly what is in it, only if nothing outside needs it, and makes every old capability to it useless | 8 frames |
| Any handle a program passes finds nothing, or a live object of the right kind that its table names, with the rights and badge stored there | 8 frames, 4 handles |
| Whatever address a program uses, it reaches nothing, or memory made for programs that was mapped there, or a device, the screen or a file that was mapped there. It never reaches a page table, a thread, a table of capabilities, unused memory or the kernel's half, and can't write to what it may execute | 8 frames that objects are made of, tables of real size with any contents, all addresses |
| Mapping, changing, moving or unmapping a page changes what that program reaches there, and nothing else that any program reaches | The same |
| A program can only map memory with a capability to it, and only ever write there if that capability allowed it | 8 frames, 4 handles |
| Every page and page table in an address space counts as one user of its memory, so the memory can't become something else while a page leads to it | 8 frames, tables of real size |
| The kernel reads a program's memory only where the program could read it itself | The same |
| What the kernel maps for itself stays out of every program's reach | The same |
| Emptying an address space removes every page and table in it, and lets go of each exactly once | Tables with 2 entries |
| A call only reaches a thread receiving on that endpoint, with the badge from the caller's capability | 3 threads, 2 endpoints, 2 notifications |
| Whoever waited first at an endpoint or notification is served first, and nobody who stops waiting changes the order of the others | The same |
| A reply only reaches the thread that called this server, and only once | 3 threads |
| Notification bits only reach a thread waiting for that notification, and none are lost | 3 threads |
| A thread that waits for calls and a notification at once gets one or the other, and only what was there for it | 3 threads |
| When a call or wait times out, no message, reply or notification can reach that thread any more, and no other thread is affected | 3 threads |
| When a server ends, its caller is released, and when an endpoint or notification is destroyed, no thread stays blocked on it | 3 threads |
| The next thread to run is one that waits, and no other that waits is before it | 3 threads |
| A thread that works for long enough goes behind one that waits, however urgent they are, so nobody starves | 3 threads |
| Work costs whoever does it and whoever waits for its result, and nobody else | 3 threads |
| Whoever yields lets one that waits go first, together with those who wait for its answer | 3 threads |
| Sleeping, waking up and starting threads never gets a thread further ahead than a fixed limit, and a new thread is as urgent as its maker | 3 threads |
| An accepted ELF segment lies in the user half and takes its data from inside the file | One program header, 8-byte file |

The proofs are about one operation at a time, which the kernel's lock makes true with several CPUs. They don't cover the lock, asm, hardware or how `kernel` uses `kcore`. The QEMU tests do.

For page tables, that leaves a few things to trust: that the CPU reads them as its manual says, which the proofs spell out in `reach` in `kcore/src/space.rs`, that `kernel` fills new tables with zeros and flushes what CPUs remember of a page before it lets go of the memory, and which addresses it takes for devices, the screen and files. A device with direct memory access can still reach all memory, so whoever drives one is trusted like the kernel.

## Easton

Easton is our own small compositor. `cargo xtask run easton` starts it instead of Weston.

Easton implements `wl_compositor`, `wl_shm`, `wl_seat`, `wl_output` and `xdg_wm_base`. The messages are the ones that Linux programs use. Only the transport is different: ring buffers in shared memory, and capabilities where Linux passes file descriptors. `user/rt/src/compositor.rs` describes it.

Each frame is drawn in a hidden part of the screen's memory, and shown when it's finished.

A program can't see the screen, other windows or keys that go to other windows, and only the input driver can report input. A program that breaks the protocol or stops reading its events loses its windows, and the others carry on. If Easton crashes, init restarts it together with the programs that had windows.

Which program is the compositor is up to init's service list, so another one can take its place.

- Up to eight programs, each with 4 MB of shared memory.
- Windows choose their own size. Unlike in Weston, they can't be resized, maximized or minimized.
- No popups, subsurfaces, clipboard, or cursors that programs draw themselves.
- There is no keymap. Programs get Linux key numbers, and `user/rt/src/layout.rs` has the US layout.
- Linux programs don't run on Minux. They also need a C library, and a `libwayland` that uses this transport.

## Weston

This is what `cargo xtask run` starts. Programs don't notice whether Weston or Easton shows their windows, and init's service list decides which one runs. It's the desktop shell, so windows can be dragged by their titles, resized by their edges, and maximized with the button or a double click on the title. F11 gives a window the full screen. Programs only ask for these, and Weston decides on the size and the place. Snake and other windows with a fixed size leave them out, and there is no button to minimize our own windows, because nothing in the panel could bring them back. The panel and the background come from Weston's own program for that, which init starts like any other. Its settings are in `user/weston/weston.ini`, which is part of the program. It has these limits:

- The terminal is Weston's own, too. For the programs in it, `forkpty` leads to the endpoint that init hands out as "console", so nothing forks. The first button in the panel opens up to four. Copy and paste work between all windows whose programs support it, with Ctrl+Shift+C and Ctrl+Shift+V or the right-click menu.
- Only one program can draw the panel and the background, the one that init gave this role.
- There is no Xwayland. The panel starts the terminal and every program with a `window` line in its `.needs` file, but only without arguments. Another button takes another `[launcher]` section in `weston.ini`, and with it an icon in the image.
- It draws with Pixman, on the CPU.

## The screen

Weston, labwc and KWin don't touch the screen themselves. They draw a whole frame in their own memory, and tell the driver `gpu` what changed. It shows all of that at once. With `--gpu` the graphics card draws the frame instead, see below. `user/rt/src/gpu.rs` describes how they talk.

- With QEMU's virtio-gpu, the desktop is as large as QEMU's window, and follows it when you change its size. `cargo xtask run` uses it if your QEMU has `virtio-vga`, which some systems keep in a package of its own.
- Without it, the driver uses the picture that the bootloader set up through VESA or UEFI. That works on every computer, but the size stays the same.
- Only the compositor can call the driver, and the driver never tells anyone what is on the screen. If it crashes, or after `service restart gpu`, the compositor hands it a new picture and all programs go on.
- The desktop is drawn on the CPU, unless you start Minux with `--gpu`, see below.

Easton and the modes without windows still use the bootloader's picture directly.

### 3D

Programs can draw on the GPU of the computer that QEMU runs on, with OpenGL ES. Try it with a triangle and a cube:

```fish
cargo xtask run --gpu
weston-simple-egl # in the terminal in Minux
gpu-test
```

The triangle is a real program from Weston, which knows nothing about Minux. Escape closes it, F11 makes it as large as the screen, and `weston-simple-egl > log` counts its pictures. The cube's window title says which GPU draws. This takes QEMU's `virtio-vga-gl`, which Fedora has in the package `qemu-device-display-virtio-vga-gl`, and OpenGL on your computer. Without `--gpu`, nothing changes, and `gpu-test` says that there is no 3D.

- The commands are those of [virgl](https://docs.mesa3d.org/drivers/virgl.html): OpenGL, more or less. The driver passes them on to QEMU, which gives them to your computer's OpenGL. `user/rt/src/gpu3d.rs` has the calls.
- OpenGL comes from Mesa, unchanged. It asks for the file `/dev/dri/renderD128`, as on Linux, and `user/libc/src/gpu.rs` stands in for Linux's driver. Programs in C find it by `pkg-config` as `egl`, `glesv2` and `gbm`. OpenGL without the ES works too, but only through `eglGetProcAddress`.
- Weston, labwc and KWin draw the desktop with the GPU too, and use the pictures of programs right there. Nothing gets copied to memory. A picture is a file, as on Linux, with a capability inside that stands for only that picture. Whoever gets it can use that one until they close it, also if its owner ended before.
- A compositor needs `gpu gpu` in the list of services, `frames` for Mesa, and a stack of 4 MB, which `minux_libc::stack::run` makes. If it can't open the card, it draws on the CPU as before.
- Without `--gpu`, `eglInitialize` fails, and programs have to draw on the CPU.
- A program needs a line `gpu` in its `.needs` file. Each one has a connection of its own, and can't reach the pictures or the memory of others. When it ends, the driver throws away everything it had.
- A downloaded program with that line asks you when it opens the card, once, like for the internet. After a no, or without `--gpu`, it finds no card and has to draw on the CPU. Its textures and buffers are cleared before it gets them, because the memory of a GPU still holds what others drew there. It can have 4 connections and 1 GB of textures and buffers. That needs OpenGL 4.4 or `GL_ARB_clear_texture` on your computer, and without that, downloads get no card.
- What this doesn't stop: there is one queue for everyone, so a program that draws without end can freeze the whole screen, and a bug in your computer's virglrenderer or graphics driver is within reach of what programs send. Commands can also take memory on the card that the driver doesn't count. So only say yes to programs that you trust not to try that.
- The commands go through your computer's virglrenderer, which has to read them safely. That is more trust than the 2D screen needs, and one reason why it's off unless you ask for it.
- All programs and the desktop share one queue to the card, so a program with a lot to draw can slow down the others. Nothing limits how much of the GPU's memory a program takes.
- If the driver crashes while the GPU draws the desktop, the compositor starts again, and all windows close. Without `--gpu`, they stay. Programs have to connect again and draw anew, as `gpu-test` does. That restart can crash QEMU itself, because of a mistake in how it resets the card. It's rarer with SDL's window than with GTK's, so `--gpu` uses SDL's if your QEMU has that. `reboot` doesn't have the problem, because init leaves the card's reset to QEMU then.

The test `fish-gpu` checks what the card draws and what downloads get, `weston-permission-gpu` asks for the card, `weston-gpu` restarts the driver while a window uses it, and `weston-egl` and `labwc-egl` run the triangle on a desktop that the GPU draws. All need a GPU or Xvfb, and are left out otherwise. `fish-gpu` and `weston-gpu` also need `libEGL.so.1` (`libegl1` on Debian and Ubuntu, `libglvnd-egl` on Fedora), because QEMU ends without it when the driver restarts.

## labwc

`cargo xtask run labwc` starts labwc instead of Weston. It has no panel and no wallpaper of its own, which is what [LXQt](#lxqt) adds. A right click on the desktop opens a menu for a terminal, and so does Super+Enter. Windows can be dragged, resized, maximized and minimized. Alt+Space opens a window's menu, and Alt+Tab goes through the windows and brings back minimized ones. Its settings are `rc.xml` and `menu.xml` in `/etc/xdg/labwc/`, in the format of [labwc-config(5)](https://labwc.github.io/labwc-config.5.html).

- On Linux, every program can ask labwc for screenshots, or for control of all windows. Here a program sees only its own windows, unless init's service list gives it one of three rights: to place panels and other layers, to see and control all windows, or to take screenshots. Nobody can press keys for someone else, or read what others copied without being pasted into. `user/labwc/src/glue.c` has the list.
- Menus and keys can only start the programs that init knows, for now the terminal.
- It draws with Pixman, on the CPU.

## LXQt

`cargo xtask run lxqt` starts LXQt's panel on labwc. The first time, it downloads [finished builds](#finished-builds) of LXQt and of KDE, which has the terminal. If there are none, it builds Qt, which takes about 10 minutes, then LXQt, which takes a few more, and then the terminal with the libraries of KDE that it needs, which can take over half an hour. What works on labwc works here too, such as Super+Enter for a terminal.

- The menu and the panel's buttons start programs through the [launcher](#services), so the panel only says a name. It gets no rights of those programs, and can't pass on its own.
- Labwc lets the panel see and control all windows, for the task bar, and place itself at the edge of the screen. The file manager, which draws the desktop, may only do the second.
- `files/etc/xdg/lxqt/` in `user/lxqt/` has the panel's settings. What you change with a right click on the panel is kept in `~/.config/lxqt/`, and what it had to say in `~/.cache/lxqt-panel.log`.
- The gear in the menu opens the settings. *Appearance* has the style, icons, colors and fonts, *File Associations* has the default programs, and *Desktop Notifications* is about those. Everything built on Qt that comes with the system follows these. They're kept in `~/.config/lxqt/` and `~/.config/mimeapps.list`. *File Associations* gets that one file of `~/.config`, with a line `file` in its needs, because the others there can say what your shell runs.
- No program is the browser or the terminal because its name is in LXQt's code. The defaults are in `/etc/xdg/mimeapps.list` and `/etc/xdg/lxqt-qtxdg.conf`, and a distro can bring its own.
- The terminal is KDE's [Konsole](https://konsole.kde.org), in both LXQt and [KDE](#kde), with tabs and split windows. Each tab is a pseudo terminal that Konsole makes itself with `openpty`, and `posix_spawn` starts the shell that `SHELL` names on it, so nothing forks. Its `.needs` file has the line `shell`, so Konsole gets what the launcher holds for shells, and hands it to those in its tabs. That is no more than it could do anyway: whoever is the terminal of a shell can type any command there. When Konsole ends, so does everything that runs in its tabs.
- A `.needs` file can also have the line `terminal`, as that of Weston's terminal does. Such a program has one shell, which comes from whoever starts it, and it holds none of the shell's rights.
- Konsole's defaults are in `/etc/xdg/konsolerc` and `/usr/share/konsole/Minux.profile`, and yours in `~/.config/konsolerc` and `~/.local/share/konsole/`. Missing are its SSH manager, its quick commands, and sounds inside the terminal. Other programs can't type into it over the bus, unless you allow that in its settings.
- A page of the settings is a program of its own, with its own needs. The one that shows them can start them because its `.needs` file has a line `launcher`: it may say the names of programs that have a window, and each gets only what its own needs say.
- Labwc draws the title bars, also for NetSurf. On Weston, NetSurf and Weston's terminal draw their own.
- Notifications show up in a corner of the screen. A program can send some if its `.needs` file has `bus talk org.freedesktop.Notifications`, with the calls that desktops on Linux use. Where they appear and how long they stay is in *Desktop Notifications* in the settings, with a button for an example. A click on one doesn't raise the window it came from.
- Alt+F2 opens the runner in the middle of the screen. Type a part of a program's name and press Enter, or a calculation such as `6*7`, whose result Enter copies. The key is in labwc's `rc.xml`. The runner starts when you press it and ends when you're done, or, after a calculation, once something else is in the clipboard.
- Labwc's keys and its menu start programs through the launcher too, so there is no service for a terminal in the list of LXQt.
- The file manager is LXQt's `pcmanfm-qt`. It's in the menu under *Accessories*, and it also draws the wallpaper and the icons on the desktop, which are the files in `~/Desktop`. A right click on the desktop has its settings. It may read `/usr` and `/etc` and change what's in your home. It has the `launcher` line, so a double click on a `.desktop` file starts that program with that program's own needs.
- The icon for your home is a link, so other desktops on the same disk can open it too. Once you delete it, it stays away, until you turn it on in the desktop's settings.
- A double click on a document opens it with the program for that type, from `mimeapps.list` or *File Associations*. The file manager hands over a capability for that one file, and no path, so the program gets nothing else, and nobody can have a program open what they can't open themselves. It may change the file if both the file manager and the `arguments` line in the program's needs may. NetSurf opens no files this way yet.
- *Open in Terminal* starts the terminal from `/etc/xdg/lxqt-qtxdg.conf`, or the one chosen in LXQt's settings, through the launcher. The file manager only says the path of the folder, and the shell can do there what every shell can.
- In the file manager there is no trash, so *Delete* is for good, and it doesn't know how much space is free. New and removed files show up within a second or two, but a new size only after a refresh.
- There is only English so far. LXQt's parts talk to each other over [the bus](#the-bus), so a page of the settings only opens once.

## KDE

`cargo xtask run kde` starts Plasma, KDE's desktop, on KWin, its window manager: the wallpaper, the panel with its start menu, tray and clock, [SDDM's login screen](#users), [Dolphin](https://apps.kde.org/dolphin/), the file manager, and [Konsole](https://konsole.kde.org), the terminal. The first time, it downloads a [finished build](#finished-builds). If there is none, it downloads KDE's sources, about 220 MB, and builds them and Qt, which takes an hour or more. After that, only what changed gets built. `cargo xtask test kde` boots it once as a test.

- These are KDE's real programs: Plasma 6.7, Dolphin, Konsole and KDE's libraries, with small patches. All that a program would load while it runs, such as Plasma's widgets, is in its one file, because Minux loads no libraries later. So no other widgets can be added.
- Plasma's shell draws on the CPU, like everything here without `--gpu`.
- The start menu and the panel start programs through the [launcher](#services), as LXQt's do. Dolphin can use your files. Plasma only gets `~/Desktop`, which it shows, and directories for its own settings in `~/.config/plasma`, `~/.cache/plasma` and `~/.local/plasma`.
- With `cargo xtask run kde --gpu`, KWin draws on the [graphics card](#3d) and has its effects that need OpenGL, such as the blur behind the start menu. Without it, KWin draws on the CPU, into memory that the [screen's driver](#the-screen) shows, and leaves them out. Only Plasma may place itself at the edge of the screen, and see and control the windows of others. KWin also shows the permission question, in front of everything.
- Dolphin's *Open Terminal Here* starts the terminal from `/etc/xdg/kdeglobals`, in that folder.
- KDE's editor and viewers aren't in the image. [Kate, Okular, Gwenview, Ark, KCalc and Elisa](user/kde/programs) are hatpaks, linked from the same build as KDE. Once installed, they open their kinds of files with a double click on the desktop or in Dolphin, which hands over that one file. For a file that nothing opens, KDE asks for a program. `dolphin` typed in a terminal can't start other programs.
- The desktops share `~/Desktop`. LXQt's icon for your home is a link there, so Plasma opens it in Dolphin without a question, and turns one from an older Minux into a link. Plasma shows the names that links have in them. A `.desktop` file that starts a program keeps its file name, and Plasma asks before it starts it.
- *Delete* in Plasma and Dolphin moves files of your home to the trash in `~/.local/share/Trash`. Minux has no list of mounted disks, so there is no trash anywhere else.
- When the mouse is on a window's button in the panel, the picture of that window stays empty: KDE sends it through PipeWire, which isn't here.
- KDE has its own look here: Breeze, and its fonts, Noto Sans and Hack. The menu is see-through without the blur that belongs behind it, because KWin needs a graphics card for that. We only change what doesn't work on Minux.
- Plasma's scripting console is locked, because scripts in there could change what Plasma runs.
- System Settings is KDE's, with the pages that have something behind them here: quick settings, global theme, colors, application and Plasma style, icons, fonts, wallpaper, window decorations and behavior, screen edges, virtual desktops, animations, window rules, general behavior, notifications, default programs, the mouse, the keyboard, shortcuts and the screen. Not there yet: pointer, users, and date and time. KWin answers the screen page itself, over the bus, and only System Settings may ask it (`bus talk org.kde.KScreen`): it changes the resolution and the scale, but doesn't rotate. The keyboard page has every layout, without the picture of its keys. It changes the desktop's settings in `~/.config/plasma`, which KWin and Plasma's shell have too, and KDE's other programs with a line `directory` for them in their needs file only read them. "Get New" and the switch to a dark theme at night are hidden, because nothing here does what they need.
- Shut down, restart and log out in the start menu show KDE's own question, which is the service `logout-prompt`. After a yes, KWin closes the windows, and Plasma asks [sessiond](#power-buttons-of-desktops) for the rest. If a program doesn't close its window, for example because it asks about a file that isn't saved, nothing happens to the computer.
- Not there yet: search, the lock screen, and KDE's other programs.

## GTK

`cargo xtask run gtk` starts LXQt with three programs that use GTK 4, also in the panel's menu: GNOME's Text Editor (`gnome-text-editor notes.txt`), and `gtk4-widget-factory` and `adwaita-1-demo`, which show what GTK and libadwaita can do. The first time, it downloads a [finished build](#finished-builds). If there is none, it downloads about 40 MB of source and builds that, which takes about 10 minutes, after Qt and LXQt.

- It's the real GTK, with the real GLib, Pango and Cairo under it. It draws with Cairo, on the CPU, and talks to labwc over Wayland. The icons are GNOME's, from Adwaita.
- The changes are few: no introspection, static libraries instead of shared ones, no list of mounted disks, and pictures in SVG that GTK draws itself instead of loading librsvg. A program that runs twice stays two, because the first one couldn't open the files of the second.
- A program gets the files in its arguments, as always. For others, Open and Save show the [file picker](#the-file-picker), in LXQt and KDE. On Weston and labwc alone there is no bus to ask over, so there those windows find nothing. What you write without a file is kept as a draft.
- Settings are in `~/.config/glib-2.0/settings/keyfile`, one file for all of these programs. What a program had to say is in `~/.cache/`, in a file with its name.
- There is no printing, no video, no spell checking and no language but English.
- Each program has all of GTK in it, because it doesn't use [shared libraries](#shared-libraries) yet. That's about 25 MB for each.

### Everyday programs

None of them is in an image. They are [hatpaks](#our-own-hatpaks), so you have them in the menu of every desktop, and keep them when you go to another one. All of them are Qt programs:

| Program | For | To install it |
| --- | --- | --- |
| [FeatherPad](https://github.com/tsujan/FeatherPad) 1.6.4 | Text files | `hatpak install featherpad` |
| [SpeedCrunch](https://speedcrunch.org) 1.2.0 | Calculating | `hatpak install speedcrunch` |
| [qView](https://interversehq.com/qview/) 7.1 | Pictures: PNG, JPEG, SVG, GIF, BMP | `hatpak install qview` |
| [qpdfview](https://launchpad.net/qpdfview) 0.5.0 | PDFs, with [Poppler](https://poppler.freedesktop.org) 26.11.0 | `hatpak install qpdfview` |
| [Simsu](https://gottcode.org/simsu/) 1.4.8 | Sudoku | `hatpak install simsu` |
| [Gottet](https://gottcode.org/gottet/) 1.2.8 | Falling blocks | `hatpak install gottet` |
| [Kate](https://apps.kde.org/kate/) 26.08 | Text files and code | `hatpak install kate` |
| [Okular](https://apps.kde.org/okular/) 26.08 | PDFs and other documents | `hatpak install okular` |
| [Gwenview](https://apps.kde.org/gwenview/) 26.08 | Pictures | `hatpak install gwenview` |
| [Ark](https://apps.kde.org/ark/) 26.08 | Archives such as `.zip` and `.tar.gz` | `hatpak install ark` |
| [KCalc](https://apps.kde.org/kcalc/) 26.08 | Calculating | `hatpak install kcalc` |
| [Elisa](https://apps.kde.org/elisa/) 26.08 | Music: MP3, FLAC, Ogg, Opus, AAC, WAV and more, with [FFmpeg](https://ffmpeg.org) 9.1 | `hatpak install elisa` |
| [Kdenlive](https://kdenlive.org) 26.08 | Editing videos, with [MLT](https://www.mltframework.org) 7.42 and FFmpeg | `hatpak install kdenlive` |

- None of them sees your files. Their Open and Save go through the [file picker](#the-file-picker), or they get the one file that you open with them by a double click. A path in a shell, as in `featherpad notes.txt`, doesn't work, as for any downloaded program. None has the internet, and only Elisa asks you for a permission: `Music` in your home, if you start it from the menu. It can only read there. If you open a song with it, it only plays that and doesn't ask. Ark gets the archive that you open, and when you unpack it, you pick the folder and Ark gets that one. New archives and "Add Files" work the same way. An archive that you opened by a double click can't be changed, only a new one, because Ark needs its folder for that. It can't open the folder in Dolphin after unpacking.
- Elisa can't change what a song says about itself, such as its title, and has no internet radio. Keys for play and pause only work in its window.
- Kdenlive asks for no permission. Every clip, folder and project is one that you pick, drop on it or open with it, and it asks where a finished video goes when you start the export. A project only has the names of its clips in it, so when you open one, Kdenlive asks for their folder and finds them there. The preview and the export only use the processor. It writes MP4 and MOV (H.264, MPEG-4, DNxHD, ProRes), MKV, AVI and sound files, but not WebM, AV1, MPEG-2 or MP3. What needs other programs doesn't work: proxy clips, transcoding, recording, speech to text, object masks and subtitles inside of the video. The effects of frei0r, OpenTimelineIO files and downloads from inside of Kdenlive are missing too.
- KDE's programs have the colors, fonts and icons that you picked in System Settings when they start. Every installed program with a window may read that one file, `kdeglobals`, and no other settings. The others keep Qt's own look. Their own settings are in their own directory below `~/.local/programs`.
- KDE's seven are in a [finished build](#finished-builds) of their own, `hatpaks`. The others are in LXQt's. Without one, their sources get downloaded, about 14 MB, checked, and compiled in a few minutes. Each has its own copy of Qt inside, about 25 MB.
- SpeedCrunch comes without its manual, which would need another part of Qt. FeatherPad can check spelling with [Hunspell](https://hunspell.github.io) 1.7.6, but there are no dictionaries yet. PDFs with pictures in JPEG 2000 show without those.
- qView shows one picture at a time. It can't go on to the next one in the directory, because it only gets the one that you opened.

## NetSurf

The round button in the panel opens it, or `netsurf example.com` in the shell. It only runs with Weston and LXQt, where it's also the default browser: `BROWSER` says so, and fish's `help` opens its pages there. `browser example.com` does the same as `netsurf`, but the prompt comes right back.

- The button opens one window, and terminals can open more. They take memory while they need it, as [Memory](#memory) explains. Those from a terminal close together with it.
- The button gives it the same as `netsurf.needs`. That's `BROWSER` in `user/init/src/services.rs`.

- There is no JavaScript, so it's for simple pages. Pictures can be JPEG, PNG, GIF or BMP, but not WebP or SVG.
- It has a few built-in fonts made of pixels.
- Its needs say `network internet`. That is every public address, and none in a private network: a web page can't make it talk to your router. No other program has this.
- From your files, it can only reach `~/.netsurf`. Cookies are there, and `log` in there says what went wrong if it doesn't start.
- When you click a link to a file, the [file picker](#the-file-picker) asks where to save it. The bar at the bottom of NetSurf's window says how it goes. It can't save pages. If you close NetSurf before a download ends, only a part of the file is there.
- NetSurf is under the GPL, version 2 only, so nothing under the GPL 3 or only under the Apache License may be built into it.

## The bus

The programs of a desktop talk to each other with D-Bus. On other systems, everyone on that bus can see who else is there, call anyone and often listen in. Here the bus is `user/bus/`, a small program of ours, and what it lets a program do is in the program's `.needs` file:

| Line | What it allows |
| --- | --- |
| `bus own NAME` | The program can have this name, so that others find it |
| `bus talk NAME` | It can call the program with this name, and hear what that one announces |
| `bus hear NAME` | It only hears what that one announces, and can't call it |

- `.*` at the end of a name stands for all that start like that, and `*` alone for every name.
- For a program, a name that isn't in its file doesn't exist. It can't find, call or hear it, and a program without such a line has no bus at all.
- Whoever calls a program can be called back by it, because that is how answers and most of D-Bus work.
- Nobody can listen to messages for someone else. The bus ignores rules that ask for that.
- A program can only hand on what it may do itself. Init gives the first ones their names, from the lines `bus` in the [service list](#services), and the launcher and the shells pass on what the needs of a program say.
- Downloaded programs never get on it.
- Programs speak the normal protocol, through libdbus in `user/dbus/`, whose source is unchanged. Underneath are calls between processes, and the socket `/var/run/bus` is only what the C library shows them.
- `GetConnectionCredentials` says by which number the [file picker](#the-file-picker) knows a program, as `org.minux.Picker`. That comes from whoever started the program. Users and process numbers aren't in there, because nothing here depends on them.
- Passing file descriptors and starting a program because someone calls it are missing. There is only one bus. Programs that look for the one of the whole system find the same with `DBUS_SYSTEM_BUS_ADDRESS`.

### Power buttons of desktops

KDE, COSMIC, GNOME and LXQt all ask systemd-logind to turn the computer off, to log out or to lock the screen. `user/sessiond/` answers to the same name, `org.freedesktop.login1`, so their buttons work without a change to each desktop. It does nothing of that itself: init turns the computer off, and the accounts service logs people out. Sessiond can only ask them for that, and who is logged in.

| Asked for | What happens |
| --- | --- |
| `PowerOff`, `Reboot` | Init does it. `CanPowerOff` is `na` on a computer that doesn't say how to turn it off |
| `TerminateSession`, `Terminate` | The accounts service logs the user out |
| `Lock` | The desktop's lock screen hears the signal `Lock`. Without one, it's an error, so that nobody believes the screen is locked. Whether there is one is the `argument` in the service list |
| `Unlock` | Always refused. Only the password unlocks, and the lock screen asks for that |
| `Suspend`, `Hibernate` and so on | Minux can't sleep yet. `CanSuspend` is `na`, and trying it is an error |
| `Inhibit` | An error, because the answer would be a file descriptor |

A program needs the line `bus talk org.freedesktop.login1`, and then it can ask for all of these. Programs from the internet can't have it. In a service list, a program also needs `env DBUS_SYSTEM_BUS_ADDRESS unix:path=/var/run/bus`. There is always one session, `1`, while someone is logged in.

A distro with a service list of its own and a desktop needs the service `sessiond` in it. `xtask/services/lxqt` has an example. For COSMIC, two things are left: its lock screen ends if `Inhibit` fails, and its settings and idle services run `loginctl` and `systemctl`.

## The file picker

A program that wants to open or save something doesn't get your directories. It asks the file picker, `user/picker/`, which is a program of its own. That has a window with your files, you pick one, and the program gets a capability for that one file. It learns its name, but not where it is, and it can't see what else is there.

- A program can only ask if its `.needs` file has a line `picker`. With `picker read`, it can't change what it opens.
- A program can also ask for a folder. Then it gets everything in there, and can make and change files in it. Your whole home and hidden folders can't be picked. Only what is written for Minux asks for one, such as Ark: Qt's own window for folders doesn't use this yet.
- With `picker paths`, a program in the terminal doesn't need any code for it. When it opens a file of yours that it doesn't have, the C library shows the picker, with the path that you typed filled in, and waits. If you pick another name there, the program still calls the file what you typed. Once picked, the file stays there for the program until it ends, so nothing asks twice. Hidden files, and files outside your own directory, just can't be opened. A program that first looks whether a file is there finds nothing, so it has to call `minux_picker_open_path` for files to read.
- Every program with Qt uses it for its usual dialogs, without a change in the program. The files show up for it in `/picked`, until it ends. Dialogs that ask for a directory are still Qt's own, and show only what the program may see anyway.
- The window says which program asks. That is the name of its file in `/usr/bin`, which the picker hears from whoever started the program, not from the program. Behind the name of a downloaded one it says "(download)".
- In KDE, the window is KDE's own, the same one as in KDE's programs. The picker asks for it over D-Bus, through `org.freedesktop.impl.portal.FileChooser`, which GNOME and others have too. KDE's side is the service `file-window`, a part of [xdg-desktop-portal-kde](https://invent.kde.org/plasma/xdg-desktop-portal-kde). It may read your files but not change them, so "New Folder" doesn't work there. It only says which path you picked, and only the picker can ask it. The picker checks that the path is in your own directory and not in a hidden one, and otherwise the window opens again and says why. LXQt, Weston and labwc have the picker's own window.
- For a new file, the program can suggest a name. The picker takes out whatever would lead to another directory or hide the file.
- It never replaces a file unless you click on "Replace", or "Overwrite" in KDE. If a program only adds to a file, that button says "Change" outside of KDE, and what is in the file stays. After "Replace", the old one is gone at once, even if the new one never arrives.
- It shows one window at a time, and others wait. When the program ends, its window closes.
- If the picker itself crashes, it starts again, but so do the shells and the browser, as with the network service.
- In C, `<minux/picker.h>` has the functions. [`rt::picker`](user/rt/src/picker.rs) explains the messages.

### Dragging files

Dropping a file on a window hands that program this one file, as if you had picked it in the file picker, and with no question: letting go there is your answer. It can also be a directory. The program finds it at its real path until it ends, and nothing else of yours.

- The program that you drag from gives what it has itself, so it can't give away more than that. The compositor only carries a key to the window where you let go, and has no right to any file.
- A window that you only drag something across gets the names of the files, as on Linux, but not the files.
- Our [libwayland](user/libwayland/src/client.c) does this below all toolkits, so programs need no changes, only the line `picker` in their `.needs` file. With `picker read`, they can't change what they get. A program from a hatpak has it once it was linked again.
- The picker checks that each file is really the one at the path that the other program says. So nobody can put a file where another program looks for its settings.
- It works for what is in your own directory, and for up to 64 files at once. Copying a file and pasting it into another program doesn't hand it over yet, because any window in front can read the clipboard.

### The portal

Programs for Linux often ask for files over D-Bus, from `org.freedesktop.portal.FileChooser` of [xdg-desktop-portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.FileChooser.html). GTK 4 does that by itself. Here, `user/portal/` answers, a small program of ours, and what the user sees is the file picker.

- A program needs the lines `picker` and `bus talk org.freedesktop.portal.Desktop`. Without the first one, the portal says no.
- The answer is an address like `file:///picked/3/notes.txt`. That path only exists in the program that asked: when it opens that, its C library gets the file from the picker. For any other program, there is nothing.
- The portal has no files, and never gets the ones that you pick. It can only tell the picker which program asks, and it has that from the bus, not from the program.
- `OpenFile` always gives one file, also to a program that would take several. The picker doesn't know about filters by type. Directories and `SaveFiles` fail.
- An address is good until the program ends. If it remembers one, it finds nothing there the next time.
- `user/portal/core` has what goes over the bus, with unit tests that run on your computer.

## Doom

Doom isn't a part of the system. It's one of [our own hatpaks](#our-own-hatpaks), so you install it once and have it on every desktop, also in the menu of LXQt and KDE:

```fish
hatpak install doom
```

The arrows move, Ctrl shoots, Space opens doors, Shift runs, Alt strafes, 1 to 7 change the weapon, Escape opens the menu and F10 quits. The mouse turns, and its left button shoots. The pointer has a position and no more, so at the left and right side of the window Doom keeps turning. In a larger window, the picture grows with it.

- Saved games and settings are in its own directory, `~/.local/programs/doom-…`, and stay there when it gets a new version. `doom -loadgame 0` starts with the first one.
- Before, Doom was in the system and kept them in `~/.doom`. They are still there, but a hatpak can't see that. To take them along, start the new Doom and quit it once, and then type `cp -r ~/.doom/.savegame ~/.local/programs/doom-*/`.
- The levels, pictures and sounds are from [Freedoom](https://freedoom.github.io) 0.13.0, inside the hatpak. It reaches nothing else, and never asks you for anything.
- `xtask/src/doom.rs` packs it. A changed Doom needs a new version in `user/doom/about`, and then GitHub publishes it.
- Doom's source is under the GPL, version 2 or later (one file needs 3), and Freedoom's data under a BSD license, which is beside it in the hatpak.

## Sound

A program can play sound if it was handed a capability for that. In the shell, that takes a line `sound` in its `.needs` file. Up to eight programs can play at the same time, in stereo with 48000 samples in a second. Nothing in Minux can listen: there is no way to ask for it, and QEMU gets a sound card without a microphone.

`cargo xtask run` tries which way of playing sound works in your QEMU: PipeWire, PulseAudio, ALSA or SDL. If none does, it says so, and Minux is silent. On Fedora, QEMU needs the package `qemu-audio-pipewire` or `qemu-audio-pa` for that.

- Doom's music comes from an imitation of the sound chip on cards from 1994, the way most people heard it then.
- In KDE, the icon in the panel is KDE's own, with the volume of everything together and of each program that plays. The volume keys work too. Plasma keeps the volume of everything, and the sound service remembers what it was for a program until Minux stops. Changing the volume is a right of its own (`volume SERVICE` in a service list), which only Plasma's shell has: a program can't make another one louder or quieter, and can't see what plays.
- KDE knows sound from PulseAudio, which isn't here. A small stand-in answers it with our sound service: `user/kde/glue/without/pulse.cpp`. There is one device and no microphone, and no page for sound in System Settings.
- Weston and LXQt have no control for the volume.

## Files

`/var` is on a disk. `cargo xtask run` makes that once, as `disk.qcow2` in this directory (6 GB, but it only takes up what is used), and never empties it. `/usr` is on another one that nobody can write to, and `/etc` comes from the image, with changes to it on `disk.qcow2`. The shell starts in `/var/home/me`, and has `cd`, `pwd` and commands like `ls` and `cp`. At the top there are only three directories:

| Path | Contents |
| --- | --- |
| `/usr` | The system. Nobody can change it while Minux runs |
| `/etc` | Settings. The image has the defaults |
| `/var` | Everything that changes, such as `/var/home`, `/var/log` and `/var/tmp` |

Each [user](#users) has a home in `/var/home`. Programs get the name and the home from `USER` and `HOME` in their environment. The first login makes `Desktop`, `Documents`, `Downloads`, `Music`, `Pictures` and `Videos` in it, and `~/.config/user-dirs.dirs`, which tells programs where they are. If you delete one, it stays away.

No program sees all of that. Init's service list says which directories each one gets, and whether it may read or write there. In `/etc` and `/usr`, a program that only has parts of them can't add anything beside those, not even files that are only in its own memory. `statvfs` says how much is free on `disk.qcow2`, and fails without a disk. There is no path that leads out of them. A program can hand on what it has, or less: a single file, for example, or a directory only to read. `user/rt/src/files.rs` has the calls.

The first files of `/etc` and `/var` come from `boot/files.tar` in the image, which the build makes from `image/`. Any other archive with those works too, for example from `tar --format=ustar -cf files.tar etc var`. Whatever doesn't fit in is left out, and the log says so. An empty disk gets a copy of the image's `/var`. After that only directories that are missing come from the image.

What is in `image/usr/` goes to the disk that Minux starts from, `target/images/minux.img`. The build adds the programs that a shell can start: each command is a file in `/usr/bin`, and what it needs is in `/usr/share/needs`, such as `ls.needs` for `ls`. Each version of Minux has a list of the files in its `/usr` with their hashes, which the bootloader loads with the kernel. The file service checks each block of a file against that when it's read, and a block that doesn't match is an error, never data. The hashes are the ones of Linux's [fs-verity](https://www.kernel.org/doc/html/latest/filesystems/fsverity.html), and files with the same contents are stored once. The bootloader checks the kernel and the other files that it loads. All that protects from damage and from changes to `/usr`, but not from someone who can also change the boot menu.

### Changing settings

Changes to `/etc` are kept as whole files on `disk.qcow2`, in a directory called `.etc` that programs can't see. A changed file hides the default with the same name, and one that was removed stays away, also when another version of Minux has a new default. Files that nobody changed always come from the version that's running. To go back to all defaults, delete that directory from Linux:

```sh
qemu-img convert -O raw disk.qcow2 disk.raw
sudo mount -o loop disk.raw /mnt
sudo rm -r /mnt/.etc
sudo umount /mnt
qemu-img convert -O qcow2 disk.raw disk.qcow2
```

A default directory can't be renamed or moved, only copied.

### Updating from inside

`system` works like [bootc](https://bootc-dev.github.io/bootc/), but it's our own. A version of the whole system is an ordinary container image, so any registry can have it.

| Command | What it does |
| --- | --- |
| `system status` | Shows the installed versions, which one runs, and which one starts next |
| `system update` | Gets the newest version of the image that starts next |
| `system switch IMAGE` | Changes to another image, such as `ghcr.io/someone/example:latest`. Updates come from there afterwards |
| `system rollback` | Goes back to the version from before |

The others only change what starts next, so type `reboot` when it suits you. `system` alone lists the commands. The version that runs stays complete, and in the boot menu, until you've had two newer ones.

- Only [signed](#signed-versions) images get in. The first time, `system switch` shows the key and asks whether you trust it. After that, the disk only takes what that key signed, and nothing older than the newest that it ever had. Nothing inside Minux can change to another key, except a version that the old one signed.
- `system` has no right to change the system. It downloads and unpacks the image, and hands the files to the service `updates`. That one never sees the internet or an archive. It computes all hashes again from what is on the disk, and checks the signature for exactly that. Only then it writes a new boot menu, as the last step, so a download that stops or a power cut at any moment leaves the old one.
- The driver of the disk lets only that service write to the boot partition.
- Files that the disk has already aren't stored twice, but each layer of the image is downloaded as a whole.
- Everyone who is logged in can update, go back and switch.
- Nothing notices yet if a new version doesn't start. Pick the old one in the boot menu then, and type `system update` or `system rollback` there.
- It only knows public images, on servers with HTTPS that aren't in a private network, with layers that are packed with gzip or not at all.
- `run console` has no internet, so only `system status` and `system rollback` work there.

#### The image of KDE

GitHub has the whole system with KDE at `ghcr.io/luohoa97/minux-kde`. After each merge into `main`, [a workflow](.github/workflows/image.yml) links it from the [finished build](#finished-builds), boots it once, signs it and pushes it. To pass, it has to draw the desktop, and nothing may crash (`cargo xtask check FILE.tar`). It takes the newest commit that has a finished build of KDE, so after a change to KDE itself, the image is a few merges behind until GitHub has compiled that. So there are two ways to use Minux, on the same disk and with the same files:

- **For every day:** `system update` in Minux, and `cargo xtask run kde --installed` to start it. That builds nothing, and starts what is on the disk.
- **To try a change before it's merged:** `cargo xtask run kde`. That adds a version from the sources here, which starts next. `system update` goes back to the newest one from GitHub.

What `cargo xtask run` builds isn't signed. It can add that to a disk that trusts a key, because whoever runs it has the disk as a file anyway. This changes nothing about the key, and images from elsewhere still need its signature.

The first `system update` asks whether to trust the key. Compare what it shows with the start of the `.pub` file.

The private key is the secret `SYSTEM_KEY` of the environment `prebuilt`, which only gives it to `main`, and nothing that was compiled runs where it is. Without it, the workflow publishes nothing. If the key is lost or replaced, disks that trust the old one refuse everything that comes after. The registry keeps the newest 15 versions, and each also has the name of its commit, so `system switch ghcr.io/luohoa97/minux-kde:COMMIT` gets exactly that one. The disk only takes it if it isn't older than what it had.

The same by hand, for any registry:

```sh
cargo xtask pack kde kde.tar                    # the whole system as a container image
cargo xtask sign kde.tar ~/system.key --to signed.tar
skopeo copy --format oci --dest-compress-format gzip docker-archive:signed.tar docker://ghcr.io/you/example
```

### Going back to an older version

When something changed since the last `cargo xtask run`, the new version goes first in the boot menu, and the two before it stay. With more than one version, the menu shows for 3 seconds. Enter starts the newest at once. To start an older version, pick it with the arrow keys and press Enter. That only counts for this once: the next start takes the first one again. `system rollback` is for longer. All versions share `/var` and the changes to `/etc`.

Homes were in `/var/users` in older versions, and the first start of a newer one moves them to `/var/home`. If you then start an old version, it makes a new, empty home. Your files are still on the disk, and are back with the newer version. What you save in that empty home ends up in `~/old-home`.

`run weston`, `run console`, `run headless` and `run blood` each have their own disk with their own versions. `run headless` has no screen to show the menu on, so it always starts the newest. `cargo clean` deletes all of these disks, but not `disk.qcow2`.

`disk.qcow2` has an ext3 file system, so Linux can open it while Minux isn't running:

```sh
qemu-img convert -O raw disk.qcow2 disk.raw           # a copy that Linux knows
debugfs -R 'ls -l /home' disk.raw                     # look inside
sudo mount -o loop disk.raw /mnt                      # or mount it
```

To start over, delete `disk.qcow2`. Changes collect in memory for half a second, or up to five if the disk is slow, or until a program calls `fsync`. Then they all go to the journal on the disk first, and to their places after that. If Minux or your computer stops at any moment, the next start finishes or drops the last changes as a whole, so files and directories stay in order. You only lose those last moments.

Before 2026-12-30, the disk was `disk.img`, with 256 MB. If there is one and no `disk.qcow2`, the next `cargo xtask run` makes the new disk with everything from it, checks that, and leaves `disk.img` as it was. Nothing uses that one any more, so delete it once you have seen that all your files are there. The same goes for the disks of distros. Older versions of Minux in the boot menu can use the new disk too: 6 GB is the most that those know. An encrypted home from before has room for 256 MB, and gets the rest at its next login. That takes about 90 MB of the disk, and a few seconds.

An old disk without a journal gets one the next time Minux starts, and keeps all its files. If the disk is too full for the 4 MB, it works as before, and Minux says so.

### Encrypted homes

**A user with a password has an encrypted home, and a user without one has an open one.** `user` shows which is which. With the password comes a recovery key, which shows only once. **If both are lost, so are the files**, and nobody can reset them, so write them down somewhere safe.

A user who had no password, like `me` at the start, gets one with `user password`. Their files are encrypted at the next login, because nothing uses them then. The login screen shows how far it is:

- Minux copies all files into the new home, saves it, and compares every byte with the old ones. Only then does the new home count, and Minux overwrites the old files with zeros and removes them.
- If the power goes out at any moment, the next login starts over, or goes on with removing the old files. The test `home-moves` cuts it off four times.
- Until the old files are gone, the disk needs room for both. If there isn't enough, `user password` says so and changes nothing. If the room runs out later, you get your old home, and the next login tries again. More than 49000 files don't fit either.
- All files get the time of the copy as their date.
- The old files are overwritten, but not everything about them. Their names can stay in places that the disk doesn't use any more, and so can files that you removed earlier. `disk.qcow2` and SSDs can also keep old blocks somewhere else. So set a password before you have secrets.

There's no way back to an open home, so an encrypted one can't lose its password. Someone who got a password from an older version of Minux can still have an open home. `user` says so, and `user password` changes that.

Each encrypted home is one file, `/var/lib/homes/NAME.luks`, with a file system of its own in it. The format is LUKS2, which Linux knows too:

- A random key encrypts everything with AES-256 in XTS mode, in blocks of 4 KB. The file has this key only encrypted, with another key that Argon2id makes from the password with 64 MB of memory. So each guess at a password is expensive. With a TPM, part of that other key is in there.
- A new password only encrypts the same key again, and the files stay as they are.
- `user remove NAME --with-home` destroys the key first. After that, even the right password opens nothing.

After a login, one more file service starts. It has only this user's home, and is the only program that gets the key. The main file service just sees encrypted blocks. When the user logs out, init ends everything of theirs, saves the home, and wipes the memory of that service.

What this protects from:

- Someone with `disk.qcow2`, or the computer while nobody is logged in, can't read files, their names, their sizes or their dates.
- Programs of another user can't get to the home. The key isn't in the computer's memory unless its user is logged in. The test `home-encrypted` looks for it there.

And what it doesn't:

- While you are logged in, your home is open for the programs that you gave it to.
- Someone who can change the kernel or the boot files can wait for your password. Nothing checks those yet.
- XTS hides files, but doesn't notice changes. Someone with the disk can damage files, or put back an older state of a home.
- Without a TPM, someone who copied the disk while you had an old password can still open that copy with it. The same goes for a copy from before you removed the user. With one, only the recovery key still opens such a copy.
- The disk shows the names of the users, and how much room a home took at most. That room stays with the home when you remove files.
- After logging out, what programs had in their windows and their memory can stay in the computer's memory until something else needs that room. No program can read it, but someone who can read the memory of the whole virtual machine can.
- Without a random number instruction in the CPU, there are no encrypted homes.

#### The TPM

If the computer has a TPM 2.0, a new encrypted home needs it. The TPM keeps a random secret for each home, and only gives it to someone who knows the password. The password and that secret make the key together:

- Argon2id makes two halves from the password. One is what the TPM wants to hear before it gives out the secret. The other never leaves the service for accounts, and is mixed with the secret. The result unlocks the home's key.
- So nobody can guess passwords with only the disk. Someone who breaks into the TPM and has the disk still has to guess, and each guess is as expensive as without a TPM. The secret alone opens nothing.
- The TPM counts wrong passwords, also after a restart or on another system. After 32 it refuses everyone, and forgives one every ten minutes. The recovery key still opens the home then. That comes on top of the waits in the login screen. It never deletes a secret because of wrong passwords, or anyone at the keyboard could destroy a home. `user` shows whose home needs the TPM, how many wrong passwords it has counted, and when it's locked.
- A new password makes a new secret, and the TPM deletes the old one. It also does that when the user is removed.

**Every encrypted home has a recovery key, which `user add` or `user password` shows once.** Write it down on paper. If you forget the password, the TPM breaks or is cleared, or the disk moves to another computer, type it in place of the password. That works at the login screen too, and the first terminal then reminds you to set a new password with `user password`, with the recovery key as the old one. It's as good as the password and the TPM together, so keep it secret. A new password doesn't change it. `user recovery` makes a new one, and the old one opens nothing any more, except in copies of the disk from before.

A home that was encrypted before there was a TPM, or before it had a recovery key, gets both at the next `user password`.

`cargo xtask run` emulates a TPM if your computer has `swtpm` (package `swtpm` in Fedora, Debian and Ubuntu). What that keeps is in `disk.tpm/`, next to `disk.qcow2`. **The two belong together: without `disk.tpm/`, only the recovery keys open the homes on that disk.** The emulated one is for trying this out and protects from nothing, because anyone who can copy the disk can copy that directory too.

What it doesn't do yet: it doesn't check which system asks, so another system on the same computer can ask the TPM too, with the password. The way to the chip isn't encrypted, so someone with wires on a real one can see what it hands over, but still needs the password. And only TPMs with the interface CRB at the usual address work. With another one, everything is as without a TPM. This was only tried with the emulated one.

`user/tpm/` is the driver. Only the service for accounts can call it, and only to keep, get and delete secrets.

#### On Linux

To open one while Minux isn't running, with the recovery key if the home has one:

```sh
qemu-img convert -O raw disk.qcow2 disk.raw
sudo mount -o loop disk.raw /mnt
sudo cryptsetup open /mnt/lib/homes/NAME.luks home
sudo mount /dev/mapper/home /media
```

It takes more work than a plain home. On an emulated CPU, which has to do the encryption step by step, writing and saving 4 MB takes about four times as long, and 50 small files about three times. A real CPU has instructions for it: there, the encryption alone does about 350 MB in a second. `cargo xtask test home-encrypted` measures it, in its log in `target/images/`.

The driver in `user/disk/` only moves blocks, and runs once per disk. The disk can have up to 21 requests at the same time, in any order, but never two about the same blocks if one of them writes. A flush first waits for all of them. The file service uses that through `user/rt/src/disk.rs`: it reads 128 KB around each block that it wants, further ahead when someone reads on, and writes up to 128 KB with one request. Nothing in there is about virtio, so a driver for another kind of disk can answer the same calls. `cargo xtask speed` measures how fast files are. A disk reads and writes memory by itself, and there is no IOMMU to limit it, so that driver is as trusted as the kernel. Init resets the disk before it frees the memory of a driver that crashed.


- About 16 MB for changes in memory, 4096 files and directories, and 32 programs at a time. One program can use all of that up.
- Nothing can move between `/var` and `/etc`, only be copied.
- No links or owners. Files that came with the image have no dates.
- `chmod` keeps the permission bits, on the disk too, and `ls -l` shows them. They are only there for programs that expect them, and nothing in Minux ever looks at them to decide something: a file with mode 000 opens and starts like any other. What a program may do depends on what it was handed. The bits that let a program run as someone else (setuid and setgid) aren't kept, because they would mean something once Linux opens `disk.qcow2`. New files have 644 and directories 755, whatever a program asks for, and `/usr` has fixed ones.

## Programs in C

Ordinary C programs can be built for Minux like for any other system. `cargo xtask sysroot` makes `target/sysroot`, with the headers, `libc.a` and settings for compilers, and prints where it is. You can move it anywhere. The target is called `x86_64-unknown-minux`, and it needs Clang and LLD:

```fish
set config (cargo xtask sysroot)/etc/x86_64-unknown-minux.cfg
clang --config=$config hello.c -o hello
```

With Make and most `configure` scripts, `CC="clang --config=$config"` is enough. CMake takes `-DCMAKE_TOOLCHAIN_FILE=.../share/cmake/minux.cmake`, and Meson `--cross-file .../share/meson/minux.ini`. `cargo xtask sysroot --libraries` adds our other libraries, such as Wayland's, and `lib/minux-opengl.o`. That is Mesa for programs with an OpenGL of their own, such as ANGLE: link it, and get everything through `minux_eglGetProcAddress`. `examples/c/` has a program with files for all three. Lua, bzip2, bc, expat and PCRE2 build and run without changes.

A program goes to `/usr/bin` in [a distro](#making-a-distro), and next to it goes a file `/usr/share/needs/NAME.needs` that says what it gets. It also runs from anywhere else without one, but only with [the terminal and some memory](#the-shell-and-its-limits). `console` lets it write in the terminal, and `memory` lets it have as much as it needs, which every C program should have. Files need an `arguments` line, as in `user/toybox/toybox.needs`.

GLib and Qt start programs with `posix_spawn`, so most programs that use them need no change. What a program wants to run in the new process before the other program starts, such as GLib's `child_setup`, is left out.

Not there: `fork`, `popen`, `wordexp`, and languages other than English in messages.

### Shared libraries

A library that several programs use, or that a program opens with `dlopen` while it runs, is built with other settings beside the usual ones:

```fish
set etc (cargo xtask sysroot)/etc
clang --config=$etc/x86_64-unknown-minux-library.cfg shapes.c -o libshapes.so -Wl,-soname,libshapes.so
clang --config=$etc/x86_64-unknown-minux.cfg main.c -o main -Wl,-Bdynamic -L. -lshapes
```

- A program that opens libraries it wasn't linked with takes `x86_64-unknown-minux-modules.cfg` instead. Then it has all of the C and the C++ library in it, because nobody knows yet what those will use.
- There is no `libc.so` and no separate loader. Each program has the C library in it, as always, and that loads the rest before `main` (`user/libc/src/libraries.rs`). So starting a program needs nothing new from the kernel or from the program that starts it, and there is only one C library in a process.
- Libraries are in `/usr/lib`, and the program's needs file says `directory /usr/lib read`. One from a hatpak looks in its own `/app/lib` first, and can also load what is in its own home. Nothing else counts: no `LD_LIBRARY_PATH`, no path in the file, and no library from anywhere else, so nobody can slip code into a system program.
- Code and what gets filled in at the start are read-only once a library runs. C++ exceptions, thread-local variables and classes work across libraries.
- A library stays until the program ends, also after `dlclose`. Not there: symbol versions, `IFUNC`, and `LD_PRELOAD`.
- The code of a library in `/usr` is in memory once, however many programs use it. The file service has it, and programs can only read and run it. What a library changes, each program has for itself. A distro with its own service list needs `use memory memory` and, as the last extra, `pool` for the service `files`. Otherwise, and for libraries outside `/usr`, each program has its own copy.
- KDE's programs share one, `/usr/lib/libkde.so`, with the parts of Qt and of KDE's libraries that they use. CMake still builds all of it as static libraries, and `cargo xtask` puts them together when it links a [finished build](#finished-builds), see `xtask/src/bundle.rs`. So it only fits the programs beside it. If you compile KDE yourself, each program has its own copy.
- What boots with the kernel, and the other desktops, have everything built in. CMake and Meson don't build shared libraries for Minux yet.

`cargo xtask test libraries` builds and runs the two in `user/libc/test/libraries`.

## Programs in Rust

Minux is a target for Rust too, also called `x86_64-unknown-minux`, with the whole standard library: files, threads, `HashMap`, TCP and so on. `cargo xtask toolchain` makes `target/toolchain`, which is your installed Rust plus that target. Tell rustup about it once, and then build like for any other system:

```fish
rustup toolchain link minux (cargo xtask toolchain | tail -1)
cd examples/rust
cargo +minux build --release --target x86_64-unknown-minux
```

Run `cargo xtask toolchain` again after a change in the C library or to another version of Rust, and `cargo clean` in your program, because Cargo doesn't notice a new C library. The standard library is Rust's own, unchanged, on top of our C library. That one has the names and types of musl, so crates see `target_os = "linux"` and `target_env = "musl"`, and most build as they are. What asks the Linux kernel directly, without the C library, doesn't work. Code only for Minux can check for `target_vendor = "minux"`.

The program goes to `/usr/bin` with a file of needs, as in C. A panic ends the whole program, since nothing here can unwind.

### Permissions

A downloaded program starts with next to nothing, and Minux asks you when it first reaches for more, like Android and macOS do. What it may ask for at all is in a file beside it: `thing.needs` for `./thing`, in the same format as those in `/usr/share/needs`. There, such a file decides. Here, it's only a question, because whoever made the program wrote it.

| Lines | What happens |
| --- | --- |
| `window`, `sound`, `picker` | It gets them without a question. A window sees only its own keys, sound can't listen, and with the [picker](#the-file-picker) you choose each file yourself |
| `network internet`, `network`, `gpu`, `directory ~/Documents`, `directory ~/Music read`, `directory ~` | Minux asks you when the program first uses that |
| Anything else | Nobody asks, and it never gets that: services, turning the computer off, other programs, your private network, the current directory, hidden directories, which have [other programs' data](#downloaded-programs), and anything that isn't yours |

Nothing asks when it starts. Once it opens a file in such a directory or connects to something, the question covers the whole screen, with your blurred or dimmed desktop behind it, and the program waits. "Allow" gives it that one thing, and "Don't Allow" is an ordinary error for it, like a file that it may not open. Minux remembers both. Escape is "not now": it gets the error too, but asks again after the next start.

- A yes to a directory is one to everything in it. With `read` after it, the question says that the program can't change anything there, and a yes gives it only that. If a new version wants to write too, Minux asks again. `directory ~` is all of your home, except hidden files and directories, which have your settings and other programs' private data.
- An answer is for that exact file, so a new version asks again. For a [hatpak](#hatpaks), it's for all versions with the same signature, and an update that wants something new makes Minux ask about that.
- Each [user](#users) has their own answers.
- What isn't in the list fails without a question. The same goes for a directory that doesn't exist when the program starts.
- `permissions` lists the answers, and `permissions forget thing` makes Minux ask again when it starts next. Neither that command nor any other program can allow something.
- Programs in `/usr/bin` never ask. What they get is up to whoever made the system.
- Only one program can show the question. The compositor knows which one from init's list, hides from all others that this is possible, and gives that one all keys and clicks until you answer. So a program can't cover the question or answer it. It could draw a window that looks similar, but your answer there would give it nothing, and it can't see your desktop to blur it. It gets only the blurred picture too.
- The buttons don't work for the first 0.7 seconds, so what you were typing isn't an answer.
- Three parts work together, and none has more than it needs. The [C library](user/libc/src/processes.rs) in your shell starts the program and leaves exactly what is on its list with the service `permissions`. That one keeps your answers, and after a yes hands over that one thing. It has nothing else to give, and only until the program ends. `ask-permission` has the question drawn and says what you chose. [`rt::permissions`](user/rt/src/permissions.rs) explains the messages.
- In KDE, the window is KDE's own, over your dimmed desktop. `ask-permission` asks for it over D-Bus, through `org.freedesktop.impl.portal.Access`, which GNOME and others have too. KDE's side is the service `ask-window`, the same part of xdg-desktop-portal-kde as for [files](#the-file-picker). It sees none of your files, only `ask-permission` can call it, and its answer only counts for the question that it shows. LXQt, Weston and labwc have a window of ours.
- A program finds your directories through `USER_HOME`, because `HOME` is its own.
- Without a desktop, in Easton and at the serial port, nothing can ask, so what is on the list fails too.
- A list of services needs the services `permissions` and `ask-permission`, a line `prompts ask-permission` for the compositor (the service whose window it is, so `prompts ask-window` in KDE) and `calls permissions` for each shell. With accounts, `ask-permission` also needs `use accounts accounts` and `confirm`, or nobody can remove a user. A distro with a list of its own has to add them.

### Hatpaks

A `.hatpak` is a program in one file, with everything that belongs to it. Installing one changes nothing in `/usr`, so it needs no new version of the system.

```sh
hatpak install thing.hatpak                     # or its https:// address
thing                                           # or from the menu of LXQt
hatpak update                                   # all, or only the names after it
hatpak remove thing                             # or uninstall
hatpak list
hatpak show thing.hatpak                        # what is in it, without installing it
```

Everyone has [our own repository](#our-own-hatpaks) from the start, under the name `hatpak`. Each hatpak can name another one that it gets updates from, and you can add any others:

```sh
hatpak remote add games https://example.com/programs   # you choose the name
hatpak install games chess                      # or only chess, if no other one has that
hatpak find chess                               # which ones have it
hatpak remote list
hatpak remote remove games                      # once nothing from there is installed
```

If more than one repository has a program, `install` asks which one you mean. Then it asks who should have it:

```
Who should have chess?

   1) just you
   2) everyone

Which one (0 to abort)? [0-2] [1]:
```

`--user` and `--system` answer that in advance, also for `remove`. Only someone who [manages the computer](#users) can choose everyone, and the system asks them once more, as for removing a user. Others aren't asked, and get it for themselves.

Which ones are there from the start is in `/etc/hatpak/remotes`, with their keys, and a distro can have its own file. `hatpak remote remove` works for those too, only for you, and they stay away after an update of the system.

Tab in fish completes the names of programs too. It uses the lists that `find`, `install` and `update` got last, so it doesn't wait for the internet, except for up to three seconds the first time.

One that came with a program is called like the end of its address. `hatpak remote add` with another name renames it.

- In LXQt, a double click on a `.hatpak` does the same. A small window shows the program's icon, who signed it and where it says it's from, and installs it after one more click. It only draws: `hatpak show` reads the file and `hatpak install` does the rest, so both ways check the same things. The window can read that one file of yours, and nothing else.
- `install` shows which program it is and where it and its updates come from, and asks if you want that. It doesn't ask about permissions. The [permission prompt](#permissions) does that when the program first reaches for something, as for any downloaded program.
- An installed program is still a downloaded one, and gets no more than those. It sees its own files in `/app`, only to read, with `/app/share` first in `XDG_DATA_DIRS`, and saves things in [its own directory](#downloaded-programs), which stays the same after an update.
- `remove` asks whether that directory should go too, and Enter leaves it there. `--delete-data` and `--keep-data` answer in advance. Deleting it also forgets what you allowed the program. It only ever deletes your own: other users keep theirs when a program for everyone goes. Nothing asks while another copy of the program still uses it.
- Every hatpak is signed. The first install remembers the key, and after that only the same key can update the program. An older version than the installed one is refused.
- The first key is taken on trust, like the first time with SSH: `install` can't know if the address you were given is the right one.
- A repository only updates programs with its own key, and it can't go back to an older list than you have seen.
- A program can't have the name of one in `/usr/bin`, and fish looks there first.
- Your own are in `~/.local/hatpak`. No downloaded program can get at that, not even by asking.
- Those for everyone are in `/var/lib/hatpak`, once for all users. Only the service `hatpaks` can write there, and it only takes programs from the repositories in `/etc/hatpak/remotes`. Such a program gets no more than your own: it asks each user, and keeps what it saves with each of them. If you have your own copy too, yours starts.
- What is in `/etc/hatpak/first` installs itself for everyone, once someone is logged in and there is internet. Each line has a repository and a program. Nothing waits for that. If that user has the program for themselves already, nothing gets downloaded. If you remove one, it stays away. A distro can have its own file, also an empty one.
- The service also updates what everyone has, soon after a login and then every six hours. The version before stays until the next login, so a running program keeps its files. Your own update by themselves too, a minute after a login and then every six hours, on every desktop with a launcher. `hatpak update` does both at once, for who can't wait.
- The menu entry only has a name, a comment, categories, the types of files that it opens and a PNG icon from the hatpak. What it starts is always that program.
- You can open a file with an installed program by a double click. It gets that one file, to change it only if its needs have an `arguments` line that says so. It opens the types that nothing else does, until you choose it for more in *File Associations*. Paths that you type after its name in a shell are only text to it.

To make one, build the program [for Minux](#programs-in-c) and put it into a directory:

```
thing/about                                     # see below
thing/bin/thing
thing/share/needs/thing.needs                   # what it needs, optional
thing/share/applications/thing.desktop          # for the menu, optional, and so is its icon:
thing/share/icons/thing.png
```

```
name thing
version 1.2
repository https://example.com/programs
summary Does a thing
```

```sh
cargo xtask key ~/programs.key                  # once. Keep it, and never publish it
cargo xtask hatpak thing ~/programs.key         # makes thing-1.2.hatpak
cargo xtask repository programs ~/programs.key "My programs"
```

The last one writes the signed list `programs/programs` for all hatpaks in that directory. Upload the whole directory to any web server with HTTPS, with nothing to run there. [`hatpak-core`](user/hatpak/core/src/lib.rs) describes both formats. A `.hatpak` can also be on another server, for example when it's too large for the first one:

```sh
cargo xtask repository programs ~/programs.key "My programs" --elsewhere large https://github.com/me/programs/releases/download/large
```

That adds the hatpaks in the directory `large`, which you upload to that address. They stay in the list the next time, also without the option. `hatpak` follows redirects, but only to HTTPS, and checks the signature wherever a file comes from.

If you lose the key, nobody who has your programs can get updates for them.

#### Our own hatpaks

The [everyday programs](#everyday-programs) are in a repository of our own, at `https://luohoa97.github.io/hatpaks`. Every user has it from the start, so `hatpak install featherpad` finds it.

GitHub fills it. After each merge into `main`, [a workflow](.github/workflows/hatpaks.yml) builds the ones whose version isn't there yet, signs them and the list, and pushes them. The key that signs them is a secret that only `main` gets, in a job where nothing that was compiled runs.

Chromium (`hatpak install chromium`) takes 11 hours to compile, so that's done by hand, and [another workflow](.github/workflows/chromium.yml) only signs it. [`user/chromium`](user/chromium/README.md) says how, and what it can't do yet.

Another program is an entry in `HATPAKS` in `xtask/src/programs.rs`, with an `about` and a `.needs` file in `user/programs/`, and an `icon.png` if it only brings its icon as SVG. After a change to one, give it a new version in `about`, such as `1.2.8-2`, or nobody gets it.

The same by hand, for a repository of your own or if GitHub can't. Nothing gets uploaded, so commit and push the directory afterwards:

```sh
cargo xtask publish ~/Projects/hatpaks ~/programs.key
```

Beside each `.hatpak` is a small text file, such as `gottet-1.2.8-source.txt`, with the address of the commit that it was built from. The GPL wants that whoever gets a program can get the source of exactly that build. So `publish` wants a commit that's on `main` on GitHub, and this repository has to be public before the first hatpak is.

## Making a distro

A distro of Minux is a container image, made with Podman or Docker outside of this repository. Two commands here do the rest: one makes the image to start from, the other turns yours into a disk that boots.

```sh
cargo xtask base                                # makes target/minux-base.tar
podman load -i target/minux-base.tar
podman build -t example examples/distro
rm -f example.tar                               # podman doesn't replace it
podman save -o example.tar example
cargo xtask run example.tar                     # or image, to only make the disk
```

[`examples/distro/`](examples/distro/Containerfile) is a small one. It has its own name, hostname and wallpaper.

- An image can only have files in `/usr`, `/etc` and `/var`. `/usr` is read-only and checked, like in Minux itself. `/etc` has the default settings, and `/var` what an empty disk starts with.
- The boot menu shows `PRETTY_NAME` from `/usr/lib/os-release`, and the date.
- `fastfetch` shows the logo in `/usr/share/fastfetch/logo.txt`, if `ID` or `ID_LIKE` in `os-release` is `minux`. So a distro brings its own by replacing that file. `$1` in it turns the text cyan, and `$2` blue. Settings for everybody go in `/etc/fastfetch/config.jsonc`.
- `/usr/lib/minux/mode` says what starts: `weston` (the default), `labwc`, `easton`, `console` or `headless`. With `weston`, a distro can also bring its own list of services as `/usr/lib/minux/services`, to start more, fewer or others, and to decide what each may use. It replaces the whole list, so start from a copy of `/usr/lib/minux/services.default` in the base image. [Services](#services) has the rest. `image` and `run` refuse a list with a mistake, and say in which line it is. The list knows programs that are part of init, and those in `/usr/libexec/`, `/usr/bin/` and `/usr/lib/minux/boot/`.
- The desktop's settings are in `/etc/xdg/weston/weston.ini`, in the format of [weston.ini(5)](https://man.archlinux.org/man/weston.ini.5). A distro's own file replaces the whole one of the base image. If it's missing or can't be read, Weston starts with the first settings. A setting that Weston can read but not carry out, such as a module that doesn't exist, can still stop it.
- Each desktop shows its own default picture behind the windows. To replace it, a distro sets `background-image` in `/etc/xdg/weston/weston.ini` for Weston, or `Wallpaper` in `/etc/xdg/pcmanfm-qt/lxqt/settings.conf` for LXQt.
- Wallpapers are PNG files in `/usr/share/backgrounds/`, with up to about 2560x1440 pixels. One that is broken or too large leaves a plain color. Weston, its panel and its terminal can read the settings, and only the panel the wallpapers, but nothing else in `/etc` or `/usr`.
- Fonts are files in `/usr/share/fonts/`: JetBrains Mono for `monospace`, and Inter for everything else. `/etc/fonts/` says which font to use for what, in the format of [fonts.conf(5)](https://man.archlinux.org/man/fonts.conf.5). A distro can add fonts and settings of its own. A program needs both directories to find fonts, only to read, and calls `fontconfig::use_fonts` first. Without them, Cairo has a plain font built in.
- `/usr/lib/minux/boot/` has the kernel and what the bootloader loads with it. That's slow, and init gets programs from `/usr` itself, so nothing else belongs there. The running system doesn't see `/usr/lib/minux/`.
- Only `FROM` and `COPY` work in the `Containerfile`. `RUN` can't, because the programs in the image are for Minux and not for Linux. The image says that it's for Linux anyway, or the tools would refuse to build on it.
- Minux has no links. A link to a file becomes a copy, which takes no more space, and a link to a directory is an error. Permissions and owners in the image are ignored.
- Layers can be compressed with gzip, but not with zstd.
- `/usr/lib/minux/image` can say where newer versions are, such as `ghcr.io/someone/example:latest`, for [`system update`](#updating-from-inside).
- More programs come from [recipes](recipes/README.md), such as ripgrep. A distro lists the ones that it wants, and `cargo xtask recipes` builds them for its image.

A newer image in a file with the same name becomes a new version on the same disk, `target/images/distro-example.img`, with the older ones still in the boot menu. Each distro also has its own `/var` and changes to `/etc`, on `disk-example.img` in this directory.

### Signed versions

With a key, a disk only takes new versions of a distro from whoever has that key.

```sh
cargo xtask key ~/example.key                   # makes ~/example.key and ~/example.key.pub
# copy the .pub file to /usr/lib/minux/key in the image, build it and save it
cargo xtask sign example.tar ~/example.key      # makes example.tar.sig
cargo xtask run example.tar
```

To let others install and update it with [`system`](#updating-from-inside), push an image with the signature inside. `--to` makes that, and adds the public key too:

```sh
cargo xtask sign example.tar ~/example.key --to signed.tar
skopeo copy --format oci --dest-compress-format gzip docker-archive:signed.tar docker://ghcr.io/you/example
```

The image has to be public. Sign each new version before you push it.

- The private key never goes into an image or a repository. `key` refuses to make one inside a Git repository, and an image with a private key in place of the public one is an error. If you lose it, nobody who has your distro can get updates for it.
- A disk trusts the key of the first image that it gets. After that it refuses versions that aren't signed with it, and those that are older than the newest it ever had. An older version in the boot menu still starts, because picking that is your choice. If the system updated itself from inside, `cargo xtask run` with an older image starts what the disk has.
- To change the key, put the new public one in the image, and sign that version with the old key.
- A signature covers everything in the version, and its name and date in the boot menu. Each version keeps its own on the boot partition. `sign` and `run` must be from the same version of this repository, or they may not agree on what's in it.
- This is about updates. Someone who can write to the disk directly can still change everything, the trusted key too, because nothing checks the bootloader.
- Minux itself, with a plain `cargo xtask run`, isn't signed. [The image of KDE](#the-image-of-kde) on GitHub is.

## Memory

Services have a fixed amount of memory, which the service list says. Everything else is in one pool, and programs take it from there when they need it. So a browser can have nearly all of the computer's memory, and it goes back when the browser ends.

- The memory service in `user/memory/` has the pool. It hands out pieces of 512 KB, and never sees what's in them. The kernel only knows regions, as before.
- A program needs a capability for its account there, which a line `memory` in its needs file asks for. With a number behind it, as in `memory 4096`, it can have only that many pages of 4 KB. All limits together can be more than there is.
- What a program takes also counts for the one that started it. When a program ends, everything goes back, together with the programs that it started.
- In C, `malloc` fails when nothing is left, and nobody else has to end for that. A thirty-second of the pool is only for services such as the desktop.
- `free` and `munmap` give blocks of 1 MB or more back at once. Smaller ones stay with the program, which uses them again.
- `mmap` only reserves addresses, and memory comes page by page when the program first uses it. So a program can reserve many gigabytes, as browsers do. The kernel sends a page fault back to the thread that caused it, and the C library in the same program gets the page (`user/libc/src/lazy.rs`). Files, `malloc`, stacks and a program's own code still take everything right away.
- If nothing is left when a program first uses a page, the program ends. `mmap` refuses what is larger than all memory that's left, except with `PROT_NONE` or `MAP_NORESERVE`.
- `mprotect` works for memory from `mmap`, and for the program's own variables if it has `memory`. Nothing can be writable and executable at once, so a compiler such as a browser's has to switch between the two. With `<minux/jit.h>`, each thread does that for itself: it either writes code or runs it, while the others go on.
- `mmap` of a file is a copy of it. So `MAP_SHARED` is refused for a file that the program can also write, and databases such as SQLite's then read it the normal way.
- Locks on parts of files work with `fcntl`, between programs too (`user/files/core/src/locks.rs`). They only stop others that ask for a lock as well, and end when the program closes the file or ends. `flock` always succeeds.
- If the memory service crashes, all programs that got memory from it end, and init starts the desktop again.

## Users

A new disk has one user, `me`, without a password. As long as that's the only one, Minux starts straight into the desktop. With a password, or a second user, it shows a login screen first. Pick a user with the mouse or the arrow keys, type the password and press Enter.

In KDE, that screen is the one of [SDDM](https://github.com/sddm/sddm), with the theme that `/etc/sddm.conf` names, which is KDE's Breeze. Of SDDM, Minux has only the program that draws it. Its themes work, but instead of PAM, it asks the accounts service. LXQt and Weston have a small one of our own, because SDDM needs parts of Qt that take long to build.

| Command | What it does |
| --- | --- |
| `user` | Shows all users |
| `user add NAME` | Asks for a password and adds a user with an empty home, which is [encrypted](#encrypted-homes) if there is one. With `--manages`, they can add and remove users too, and must have a password. With `--with-home`, they get the home with that name that is there already. With either, Minux asks you first |
| `user remove NAME` | Removes a user, but keeps the files. With `--with-home`, those go too. That takes your password |
| `user password` | Changes your own password. The first one [encrypts your home](#encrypted-homes) at the next login |
| `user recovery` | Makes a new recovery key for your home. The old one stops working |
| `logout` | Ends all your programs and shows the login screen. So does the last button in the panel, which asks first |

- There is no root and no administrator. A user is a name, a home, and what init hands to their programs when they log in. That's one home and nobody else's, and a program can't even see that there are others.
- Only one user is logged in at a time. To switch, log out first.
- The accounts service, `user/accounts/`, has the list of users, in `/var/lib/accounts`, where no program of a user can reach it. It keeps nothing of a password: the encrypted home itself shows whether it's right. It decides who may do what, and init only starts the desktop when it says so.
- **Who manages users must have a password**, or anyone at the keyboard could. `me` manages users and starts without one, so the first `user add`, `user remove` or change to the programs for everyone asks for a new password first. Everything else works without one. They can't remove it again either.
- Who manages users can add and remove them, but not change their passwords, and nobody can remove themselves. They can still get at a home that isn't [encrypted](#encrypted-homes), by removing its user and adding the name again `--with-home`.
- Before it removes a user, or adds one with `--manages` or `--with-home`, it asks for your password. The accounts service insists on that and checks the password itself, so the command can't go around it. A yes counts once, for that one thing and for 10 seconds. `logout` and the button in the panel can only log out: their capability is good for nothing else.
- After five wrong passwords in a row, the next try only counts after 30 seconds, then after a minute, and so on up to 15. That's the same count at the login screen, in the prompt and in `user password`. It's on the disk before you hear that a password was wrong, so neither a restart nor pulling the plug helps: the current wait then starts again from the beginning. Only the right password clears it. Versions of Minux from before this don't know the file, so whoever starts one of those from the boot menu gets around the wait, but not around the TPM's.
- If an encrypted home can't be opened after the login, or its service ends, you're logged out, and the login screen says so. Init tells it with the environment variable `LOST_HOME`.
- Each user gets one of KDE's pictures for users, as `/var/lib/AccountsService/icons/NAME`. SDDM's login screen and Plasma's start menu show it from there, as they do on Linux. There's nothing yet to choose another one with.
- Each user has a number, from 1000. It's only for ported programs that ask for one, and nothing in Minux decides by it.
- If the list of users can't be read, nobody can log in, and `disk.qcow2` keeps everything.
- **A user without a password has a home that isn't encrypted**, and whoever has `disk.qcow2` can read it. Older versions of Minux in the boot menu, and `run console`, `run headless` and `run easton`, know nothing about users: they start as `me`, without a password. Once the home of `me` is encrypted, they show an empty one.

## Services

Init starts every service, gives each only what its list says, and starts it again if it crashes. In a shell:

| Command | What it does |
| --- | --- |
| `service` | Shows all services and how they are |
| `pstree` | The services that run, and the programs that you started from this shell |
| `service restart NAME` | Ends one and starts it again. After `service restart compositor`, the panel and the terminals come back, but all open windows are gone. Init refuses for the file service and the disk drivers, because files could get lost, and for the memory service, because every program would end with it |
| `service stop NAME` | Ends one until you start it again or the computer reboots, and says what else stops because it needs that one. `service stop netcard` cuts the internet, for example. Init refuses for the same services as with `restart`, and if no working shell would be left to start it again. On a desktop, that's so for `net`, `sound`, `compositor`, `gpu` and the keyboard |
| `service start NAME` | Starts one that is stopped, and then all that waited for it. Terminals that ended with it stay closed |
| `poweroff`, `reboot` | End all programs, write everything to the disk, and only then turn the computer off or restart it |

The computer's power button, or `system_powerdown` in QEMU's monitor, does the same as `poweroff`. Programs get no warning, so save first.

The drivers of the network card and the sound card can crash or restart alone. They are clients of the network and the sound service, which own the memory for packets and sound. A download goes on once the driver is back, and sound has a short gap. If the service itself crashes, the driver and all programs that use it end too. The disk drivers aren't like that yet.

Each of our own commands explains itself with `--help`. To add an option to one, add a field to its struct in `user/commands/src/lib.rs`. They use [getargs-derive](https://crates.io/crates/getargs-derive), which looks like clap. Clap itself needs Rust's standard library, and would make each of these programs five times as large.

Restarting services, stopping and starting them, and turning the computer off are three capabilities, and only the user's shells and the launcher that starts them have those. Fish passes one on only to a program whose needs file asks for it with a line `restart`, `stop` or `power`.

A [distro](#making-a-distro) can bring its own list, which the bootloader loads with the kernel as a file called `services`. `user/init/list/src/lib.rs` describes the format. Services with a line `user` only run while someone is logged in, and those with `login-screen` only while nobody is. One with `with-user` always runs, and starts again when someone logs in, because it has something of theirs, such as KWin with its settings. The `frames` of a service have to be enough for the program and its `memory`. `cargo xtask` checks that for our own programs in the lists of this repository, each time it builds them. It replaces the whole list. If it has a mistake, the log says in which line, and init starts only fish on the whole screen, with your files.

## The shell and its limits

Fish finds programs in `/usr/bin`, like anywhere else. A file for each in `/usr/share/needs` says what it needs, and it gets that and nothing more, out of what fish itself was handed by init. With `directory`, it's only the one where the shell is, and what is in it. `directory /usr/share/netsurf` is for only that one, and `directory ~/.netsurf` for one of the user's own, which is made if it's missing. With `read` at the end, the program can't change anything in there. A program can have eight of those. A program also gets the open files of its redirections and pipes, whatever its needs say, because you typed those. Environment variables are only settings. They never let a program do anything.

Commands such as `cat` get only the files in their arguments, so `cat file.txt` can read that file, and can't even find the one beside it. Lines with `arguments` in `user/toybox/toybox.needs` say which arguments are files and what the command does with them, and [`arguments.rs`](user/rt/start/src/arguments.rs) explains how to write those. A command without such a line gets no files. The C library does this when a program starts another one, so it's the same for every shell, and fish knows nothing about it.

- A file is only to read, unless the line says that the command changes it. For a directory, that includes what is in it.
- A command that writes to a file that isn't there yet, such as `nano new.txt`, `touch new.txt` or `tee new.txt`, gets only that name. It can make the file, and still knows nothing about the rest of the directory.
- To remove or rename a file is to change its directory. So `rm a`, `mv a b`, `sed -i` and `cp -r a b`, if there's no `b` yet, get the directory that it's in.
- `ls`, `tree`, `find`, `du` and `grep -r` without files get the current directory, only to read. `md5sum -c` gets it too, because the files to check are only named in another file.
- Fish replaces `*.txt` with the names before that, so those are files like any others. 96 are the most for one command.
- What a script for `sed` names with `r` or `w` isn't in the arguments, so that doesn't work. `find -delete` empties a directory, but can't remove that directory itself.

To end programs that run in the background, use `kill %1` with the number that `jobs` shows, `kill` with a process number, or `kill (jobs -p)` for all of them. `kill` can end only the programs in its arguments, and only if the same shell started them. Fish hands it a capability for each of those, and each can do nothing but end that one. So a program in another terminal, or a service, is out of its reach. That's what the line `end` in `kill.needs` asks for.

`ps`, `top`, `pgrep` and `pkill` are the real ones, and they read `/proc`. There is no such list in Minux, so each of them has a `/proc` of its own, with only the shell that started it, the programs that this shell started, and itself. The shell is number 1. The line `processes` in a needs file asks for that. To see a program doesn't allow to end it: only `pkill` can, because of its line `processes end`, and even that can't end the shell. So `pkill netsurf` ends yours, and never somebody else's.

Any other program can be started too, such as `./thing` in your own directory, and it doesn't need `chmod +x`. But Minux knows nothing about it, so it gets only the terminal, at most a quarter of the memory (half for a [hatpak](#hatpaks), which you installed), and a [directory of its own](#downloaded-programs): no other files, not even those in its arguments, no network, no windows and no sound. You can still hand it a file with `./thing < file.txt`, or with a pipe. What counts is where a program is, not what it's called, so `./cat` gets nothing from being named like `cat`. With a `.needs` file beside it, it can [ask for more](#permissions), and you decide. The same goes for scripts: whatever program a script names after `#!`, that gets the script itself to read, and no more than any other download.

What you type goes only to the shell, or to the program that the shell put in front. A program that you started with `&` can write in the terminal, but if it reads, it waits until `fg` gives it its turn. No program can type for you: there is no request for that, and terminals don't repeat what a program told them, such as the title of their window.

`unzip album.zip` and `tar xf album.tar.gz` can only read the archive, and change the current directory or the one after `-d` or `-C`. So whatever names are in an archive, nothing lands anywhere else. To only list one, with `unzip -l` or `tar tf`, takes no directory. `tar czf album.tar.gz album` makes one, and `tar xf` reads zip files too.

The limits of all that:

- `tar` and `unzip` know gzip, xz and what most zip files use, but not bzip2 or zstd. Links in archives can't be unpacked, and files get the present as their date. If the directory after `-d` isn't there yet, `unzip` can change the one that it will be in. `tar` needs its action as a letter: `x`, not `--extract`.
- `tree` needs a value right after its letter or as the next argument, so `tree -aL 2` works and `tree -La 2` doesn't. `--gitignore` only sees the `.gitignore` files in the directories that `tree` shows, not those above.
- `wget` and `curl` get the whole current directory, to save files there.
- `nano` has the files that you started it with. When you save under another name, or insert another file with Ctrl-R, the [file picker](#the-file-picker) opens, and nano gets only the file you pick there. Ctrl-T in those questions opens it without a name. Without a desktop there is no picker, so there nano can only use the files that you started it with, and says so. Running commands from it doesn't work. Your own settings go to `~/.config/nano/nanorc`.
- Ctrl-Z doesn't stop a program. Start it with `&` instead, and `fg` brings it back.
- `kill` always ends a program at once, whichever signal you name, so that program can't save anything first or refuse. Those that would stop a program or wake it up don't work. So does `pkill`. There is no `killall`, but `pkill -x NAME` does the same for what this shell started.
- `ps` and `top` show the programs that were there when they started: later ones don't appear, and ended ones go away. `top` can't end a program or change how urgent it is. A program counts as running (`R`) if a CPU worked for it since the last look, and as asleep (`S`) otherwise.
- `uptime` and `top` say `nan` for the load average, because nobody counts how many programs wait for a CPU. In `top`, the load of the CPUs is only that of the programs it shows. `free` and `top` count the memory for programs, without the kernel's and the services' own.
- From procps, `vmstat`, `slabtop`, `pmap`, `pwdx`, `sysctl`, `tload`, `hugetop`, `w` and `pidwait` are left out, because Minux has no answers for them, and `watch`, because it needs `fork` and `sh`. `kill` is still the one from toybox.
- `fastfetch` leaves out what it can't know. Nobody tells it the number of CPUs, the screen's size, the graphics card or the network's addresses, and it can't use the network. Its memory is what there is for programs, without the kernel's, and its disk is the one with your home. Your settings go to `~/.config/fastfetch/config.jsonc`.
- Fish's manuals and translations aren't built in. In Weston, `help` opens the manual on the web.
- `wget` doesn't notice when a download is cut off, even with `https://`: toybox looks neither at the length that the server promised nor at what `tls_close` says about it. For the same reason, it waits until the server hangs up, which can take seconds after the last byte. `curl` does neither.
- Our own terminal, in Easton and without windows, shows only ASCII and can't scroll back. Weston's can, with the wheel.
- At the serial port, Minux can't know the terminal's size and assumes 80 by 24 characters. If nothing reads the port's output, its driver stops, and init restarts it with the shell.
- US keyboard layout only, except in KDE, where System Settings has all of them. The login screen stays with US.

### Downloaded programs

A program outside `/usr/bin` can save things in one directory, such as `~/.local/programs/thing-33d18558…` for `./thing`. It has no other, and it finds this one as its home, in `HOME`. The [C library](user/libc/src/downloads.rs) makes it when the program starts, and removes it when the program ends without having saved anything. To see them all, use `ls ~/.local/programs`, and `rm -r` to delete one.

- The directory belongs to that exact file, by its SHA-256 hash. The name in front is only for you. So another program that is also called `thing` gets another directory, and you can rename or move the program and it still finds its own.
- A program from a [hatpak](#hatpaks) keeps its directory after an update, because the same key signed it.
- Any other new version is another file, so it starts with an empty directory. Nobody can tell yet whether it's really by the same people. If you trust it, run it once, and move what the old one saved while the new one is running.
- For a script, the hash is of the script and of the program after `#!`, if that is a download too.
- The file service limits each directory to a quarter of the disk and 2048 files and directories. What you put there counts too. Several programs together can still fill the disk.
- Its `HOME` is the only place it knows, so its `~/.config`, `~/.cache` and `~/.local/share` are in there. The `XDG_…_HOME` variables of your shell or desktop aren't passed on, because they name your own directories.
- Older versions of Minux had these directories in `~/Programs`. The file service moves them when it starts, or at the login for an encrypted home, by giving them a new name, so nothing gets copied. Anything else in `~/Programs` is yours and stays. If you go back to an older version, programs start with nothing there, and what they had waits in the new place. What they save in the meantime is kept beside it afterwards, as `thing-33d18558…-old`.
- This only works in `/var/home/NAME/.local/programs`. With another `HOME` in the shell, a download gets no directory.
- If the shell ends before the program does, an empty directory can stay.

## Limits of the Blood service

- Blood code is compiled for Linux with musl, and `minux-libc` stands in for musl. It has the functions that Blood 0.0.26 links to, and another version may need more.
- One thread only. It has no files or environment variables.
- Unmodified Linux programs don't run.

## License

Minux has two licenses:

- **[GPL-3.0-only](LICENSE)** for the kernel, the services, the drivers, Easton, the shell and the rest, unless listed below.
- **[MIT](LICENSE-MIT)** for our code that gets built into every kind of program, so that a program can have any license: `abi/`, `elf/`, `wayland/`, `user/rt/`, `user/window/`, `user/virtio/`, `user/files/protocol/`, `user/libc/`, `user/libc-archive/`, and what we added to the C libraries below.

Each `Cargo.toml` names the license of its crate. Work by others keeps its own:

- A patch in `recipes/` is under the license of the program that it changes. The programs themselves aren't in this repository, and each brings its license to `/usr/share/licenses`.
- [Fish](https://github.com/fish-shell/fish-shell/blob/4.10.0/COPYING) is under the GPL 2 only, and so is our change to it in `user/fish/minux.patch`. It's a program of its own, and only the parts of Minux with the MIT license are built into it.
- [Cairo](user/cairo/COPYING) is under the LGPL 2.1 or the MPL 1.1, whichever you like. Section 3 of that LGPL allows any use under the GPL 2 or later too.
- [Qt](https://github.com/qt/qtbase/tree/v6.11.2/LICENSES), as far as we use it, is under the LGPL 3, the GPL 2 or the GPL 3, whichever you choose, and so is our change to it in `user/qt/minux.patch`.
- LXQt and its libraries are under the [LGPL, version 2.1 or later](user/lxqt/source/lxqt-panel/LICENSE), and so are our changes in `user/lxqt/minux.patch`. The parts from KDE have the LGPL 2.1 or 3, and the one from Qt the same licenses as Qt. Their `LICENSES` directories have the texts. The icons are from KDE's Breeze, under the [LGPL 3 or later](user/lxqt/files/usr/share/icons/breeze/COPYING-ICONS), and the wallpaper is LXQt's, under [CC BY-SA 3.0](user/lxqt/files/usr/share/backgrounds/License). The [file manager](user/lxqt/source/pcmanfm-qt/LICENSE) is under the GPL, version 2 or later, and so is the list of file types in `user/lxqt/files/usr/share/mime/`, from shared-mime-info. It's a program of its own. [libexif](user/lxqt/source/libexif/COPYING) has the LGPL 2.1 or later, and [muParser](user/lxqt/source/muparser/LICENSE), which calculates for the runner, the BSD 2-Clause License.
- [SDDM](https://github.com/sddm/sddm), which gets downloaded too, is under the GPL, version 2 or later, and so is our change to it. Its parts for themes have the MIT license.
- KDE's packages aren't in this repository. Dolphin and Plasma are under the GPL, mostly version 2 or later, and KDE's libraries mostly under the LGPL 2.1 or later. Each file names its license, and the texts are in the `LICENSES` directory of each package. Our changes in `user/kde/patches/` have the license of the files that they change. The files in `user/kde/glue/interfaces/` and `user/kde/glue/generated/` are from KDE's packages too. KWin, under the GPL, version 2 or later, also has Little CMS and libepoxy inside, both under the MIT license, and is built with Vulkan's headers, under the Apache License 2.0 or the MIT license.
- Of the [everyday programs](#everyday-programs), FeatherPad and Simsu have the GPL 3 or later, qView the GPL 3, SpeedCrunch and qpdfview the GPL, version 2 or later. Poppler, in qpdfview, has the GPL, version 2 or 3, and Hunspell, in FeatherPad, the MPL 1.1, the GPL 2 or the LGPL 2.1, whichever you choose. What we change in them has the same licenses. Gottet, one of [our own hatpaks](#our-own-hatpaks), has the GPL 3 or later. Kdenlive is under the GPL 3, MLT under the LGPL 2.1 or later, with parts under the GPL, version 2 or later, and x264 under the GPL, version 2 or later. With x264 in it, so is our FFmpeg, also the copy in Elisa. KDDockWidgets, in Kdenlive, has the GPL, version 2 or 3.
- [labwc](user/labwc/LICENSE) has the GPL, version 2 only, so its program has nothing in it that is only under the GPL 3 or the Apache License. [wlroots](user/wlroots/LICENSE) and [libxml2](user/libxml2/COPYING) have MIT licenses. [GLib](user/glib/COPYING) and [FriBidi](user/fribidi/COPYING) are under the LGPL, version 2.1 or later, and [Pango](user/pango/COPYING) under version 2 or later.
- GTK, GLib, Pango, GdkPixbuf, FriBidi, libadwaita, GtkSourceView and libspelling, which `cargo xtask run gtk` downloads, are under the LGPL, version 2.1 or later, or some of them version 2 or later, and so are our changes in `user/gtk/patches/`. Cairo has the LGPL 2.1 or the MPL 1.1, Graphene, libepoxy, HarfBuzz, libxml2, LibSass and wayland-protocols have MIT licenses or much like them, PCRE2 the 3-clause BSD license, and libtiff its own. GNOME's Text Editor is under the GPL, version 3 or later. The Adwaita icons are by the GNOME Project, under the LGPL 3 or CC BY-SA 3.0, whichever you choose, and come with both texts in `/usr/share/licenses`. The headers in `user/gtk/headers/` from Khronos have the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0) and the MIT license.
- [zlib](user/zlib/LICENSE) and [libpng](user/libpng/LICENSE) have licenses of their own that allow any use. The pictures in `user/weston/source/data/` are under the MIT license, see its [COPYING](user/weston/source/data/COPYING) too.
- [FreeType](user/freetype/LICENSE) has its own license, [FTL](user/freetype/FTL.TXT), or the GPL, version 2 or later, whichever you choose. Programs under the GPL 2 need the second one. [Expat](user/expat/LICENSE) has the MIT license, and [fontconfig](user/fontconfig/LICENSE) one much like it. [HarfBuzz](user/harfbuzz/LICENSE) has an old form of the MIT license.
- LLVM's C++ library, in `user/cxx/source/`, has the [Apache License 2.0 with exceptions](user/cxx/source/libcxx/LICENSE.TXT) that also allow programs under the GPL 2.
- The [pictures for users](image/usr/share/plasma/avatars), from KDE's Plasma, are in the public domain (CC0), here as smaller copies.
- JetBrains Mono and Inter, in `image/usr/share/fonts/`, have the SIL Open Font License, which is beside each. So does Noto Sans, in `user/kde/files/usr/share/fonts/`. Hack, beside it, is under the MIT license and the one of Bitstream Vera.
- [Weston](user/weston/LICENSE), [Pixman](user/pixman/COPYING), [libwayland](user/libwayland/LICENSE) and [libxkbcommon](user/xkbcommon/LICENSE) have MIT licenses. The [keyboard layouts](user/xkbcommon/data/README.md) from xkeyboard-config have [similar ones](user/xkbcommon/data/COPYING). Bison made libxkbcommon's parser, whose GPL has an exception that allows any use in a program like this.
- [Mesa](user/mesa/source/license.rst) has the MIT license, and some of its files have similar ones, which each file names. [libdrm](user/libdrm/source/xf86drm.c) has the MIT license too.
- The parts of musl in `user/libc/musl/` have the [MIT license](user/libc/musl/COPYRIGHT), its regular expressions the 2-clause BSD license, and some of its mathematics a similar one from Sun.
- The font, Terminus, in `user/rt/font/`, has the [SIL Open Font License](user/rt/font/OFL.txt).
- [Toybox](user/toybox/source/LICENSE) has the 0BSD license.
- [liblzma](user/liblzma/source/COPYING) has the 0BSD license.
- [nano](user/nano/source/COPYING) is under the GPL 3 or later, and the part of [Gnulib](https://www.gnu.org/software/gnulib/) that comes with it under the LGPL or the GPL. Its settings and colors in `image/` belong to it.
- [ncurses](user/ncurses/source/COPYING) has a license like the MIT one, which also asks not to use the authors' names in advertising.
- [libarchive](user/libarchive/source/COPYING) has the BSD 2-Clause license, and a few of its files have similar ones or are in the public domain.
- [procps](user/procps/source/COPYING) has the GPL, version 2 or later, and its library in `user/procps/source/library/` the [LGPL](user/procps/source/COPYING.LIB), version 2.1 or later.
- [fastfetch](user/fastfetch/source/LICENSE) has the MIT license, and so do [yyjson](https://github.com/ibireme/yyjson), which comes with it, and what we added.
- [tree](user/tree/source/LICENSE) has the GPL, version 2 or later.
- [Mbed TLS](user/mbedtls/source/LICENSE) has the Apache License 2.0 or the GPL, version 2 or later, whichever you choose. What we added to it is under the MIT license.
- [Chromium](https://source.chromium.org/chromium/chromium/src/+/main:LICENSE) has the 3-clause BSD license, and so do our changes in `user/chromium/`. The page `chrome://credits` in it has the licenses of the many projects inside.
- [NetSurf](user/netsurf/source/netsurf/COPYING) has the GPL, version 2 only. The libraries it comes with, beside it in `user/netsurf/source/`, are under the MIT license, and so is what we added. Its picture in the panel is cut out of `netsurf.png` and has the MIT license too, like all of NetSurf's artwork.
- [libjpeg-turbo](user/libjpeg/source/LICENSE.md) has the license of the Independent JPEG Group and the 3-clause BSD license. This software is based in part on the work of the Independent JPEG Group.
- [curl](user/curl/source/COPYING) has its own license, much like the MIT one.
- [libdbus](user/dbus/LICENSE) has the Academic Free License 2.1 or the GPL, version 2 or later, whichever you choose. What we added to it is under the same.
- Plasma's wallpaper, [Waterfall](user/kde/files/usr/share/wallpapers/Next/metadata.json) by Krystian Zajdel, scaled down here to 1920x1080, is under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/).
- The [list of trusted certificates](image/usr/share/certificates/README) is Mozilla's, under the Mozilla Public License 2.0.
- For Doom and its data, which are only in its hatpak, see [Doom](#doom).
