#!/usr/bin/env python3
"""Takes what Minux needs from a release of Mesa. Replaces `source`, `generated.tar.xz` and
`files.txt`.

    ./import.py ~/Downloads/mesa-26.2.8 ~/Downloads/wayland-protocols-1.50

Mesa's own build says which files that is, so this needs Meson, Ninja, Bison, Flex, a C
compiler, and Mako, PyYAML and packaging for Python. The rest comes from this repository.
`cargo xtask sysroot` must have run. Building Minux needs none of that.

`source` has the files that the compiler read, unchanged. What Mesa's scripts write is 67 MB,
mostly tables, and only 1 MB when it's compressed. `files.txt` has the C and C++ files, after
the flags for them.
"""

import os
import pathlib
import re
import shlex
import shutil
import subprocess
import sys
import tarfile
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
USER = HERE.parent
ROOT = USER.parent

OPTIONS = """
    buildtype=release gallium-drivers=virgl vulkan-drivers= platforms=wayland egl=enabled
    gbm=enabled glx=disabled glvnd=disabled gles1=disabled gles2=enabled opengl=true
    llvm=disabled zstd=disabled zlib=disabled shader-cache=disabled xmlconfig=disabled
    expat=disabled valgrind=disabled libunwind=disabled lmsensors=disabled build-tests=false
    video-codecs= gallium-va=disabled
""".split()

# What Meson finds, but Minux only pretends to have it.
NOT_THERE = ["DLADDR", "DL_ITERATE_PHDR", "CET_H", "RENDERDOC_INTEGRATION"]
# libwayland has these, but Meson can't try it, because it links nothing here.
THERE = ["-DHAVE_WL_DISPATCH_QUEUE_TIMEOUT", "-DHAVE_WL_CREATE_QUEUE_WITH_NAME"]


def run(*command, **more):
    result = subprocess.run(command, stdout=subprocess.PIPE, text=True, **more)
    if result.returncode != 0:
        sys.exit(f"{command[0]} failed: {result.stdout[-4000:]}")
    return result.stdout


def cross_file(work):
    llvm = next((ROOT / "target").glob("llvm-*/llvm-*"))
    headers = next((llvm / "lib/clang").iterdir()) / "include"
    common = """--target=x86_64-unknown-linux-gnu --sysroot=/none -march=x86-64 -nostdinc
        -mlong-double-64""".split()
    ours = [f"-UHAVE_{name}" for name in NOT_THERE] + ["-include", f"{HERE}/src/minux.h"]
    last = ["-idirafter", f"{USER}/libc/include", "-idirafter", str(headers)]
    cpp = ["-nostdinc++", "-isystem", f"{USER}/build-c/libc++"]
    cpp += ["-isystem", f"{llvm}/generic-w64-mingw32/include/c++/v1"]
    library = ROOT / "target/sysroot/lib"
    link = common + ["-static", "-nostdlib", "-fuse-ld=lld", f"-L{library}"]
    link += [f"-Wl,-T,{library}/minux.ld", "-Wl,--gc-sections"]
    end = ["-lc", "-lclang_rt.builtins"]
    file = work / "minux.ini"
    file.write_text(
        f"""
[binaries]
c = '{llvm}/bin/clang'
cpp = '{llvm}/bin/clang++'
ar = '{llvm}/bin/llvm-ar'
strip = '{llvm}/bin/llvm-strip'
pkg-config = 'pkg-config'
[properties]
pkg_config_libdir = '{work}/packages'
needs_exe_wrapper = true
[built-in options]
c_args = {common + ["-ffreestanding", "-fbuiltin"] + ours + last}
cpp_args = {common + cpp + ours + last}
c_link_args = {link + end}
cpp_link_args = {link + ["-lc++"] + end}
# Some of it would be shared libraries elsewhere. Those are never linked here.
b_staticpic = true
b_pie = false
b_lundef = false
[host_machine]
system = 'linux'
cpu_family = 'x86_64'
cpu = 'x86_64'
endian = 'little'
"""
    )
    return file


def packages(work, protocols):
    """What Mesa asks pkg-config about."""
    place = work / "packages"
    place.mkdir()

    def add(name, version, *includes, more=""):
        flags = " ".join(f"-isystem {USER / include}" for include in includes)
        text = f"{more}Name: {name}\nDescription: {name}\nVersion: {version}\n"
        (place / f"{name}.pc").write_text(text + f"Cflags: {flags}\n")

    wayland = ["libwayland/source/src", "libwayland/config/generated"]
    add("libdrm", "2.4.134", "libdrm/source", "libdrm/source/include/drm")
    add("wayland-client", "1.26.0", *wayland)
    add("wayland-server", "1.26.0", *wayland)
    add("wayland-egl-backend", "3", "libwayland/source/egl")
    add("wayland-protocols", "1.50", more=f"pkgdatadir={protocols}\n")
    scanner = work / "bin/wayland-scanner"
    scanner.parent.mkdir()
    add("wayland-scanner", "1.26.0", more=f"wayland_scanner={scanner}\n")
    expat = ["random_getentropy", "xcs", "xmlparse", "xmlrole", "xmltok"]
    files = [USER / f"expat/source/{name}.c" for name in expat]
    files += [USER / f"libwayland/source/src/{name}.c" for name in ["scanner", "wayland-util"]]
    includes = [f"-I{USER / include}" for include in wayland + ["expat/config", "expat/source"]]
    run("cc", "-O2", "-w", "-D_GNU_SOURCE", "-o", scanner, *includes, *files)
    return place


def main():
    source, protocols = (pathlib.Path(path).resolve() for path in sys.argv[1:])
    work = pathlib.Path(tempfile.mkdtemp(prefix="mesa-"))
    place = packages(work, protocols)
    build = work / "build"
    paths = {
        "PATH": f"{work}/bin:{os.environ['PATH']}",
        "PKG_CONFIG_PATH": str(place),
        "PKG_CONFIG_PATH_FOR_BUILD": str(place),
    }
    environment = os.environ | paths
    options = [f"-D{option}" for option in OPTIONS]
    setup = ["meson", "setup", "--wrap-mode=nofallback", "--cross-file", cross_file(work)]
    run(*setup, *options, build, cwd=source, env=environment)

    def ninja(*arguments):
        return run("ninja", *arguments, cwd=build, env=environment)

    def path(text):
        return pathlib.Path(os.path.normpath(build / text))

    def ours(path):
        """Where a file is in this directory, if it's Mesa's."""
        for start, name in [(build, "generated"), (source, "source")]:
            if path.is_relative_to(start):
                return f"{name}/{path.relative_to(start)}"
        return None

    # Compiling says which headers it needs. What fails to link doesn't matter.
    print("Compiling Mesa, which takes some minutes")
    targets = ninja("-t", "targets", "all").splitlines()
    libraries = [line.split(":")[0] for line in targets if re.search(r"\.so[.0-9]*: ", line)]
    libraries = [name for name in libraries if "symbols" not in name]
    commands = [shlex.split(line) for line in ninja("-t", "commands", *libraries).splitlines()]
    commands = [c for c in commands if "-c" in c and "/clang" in c[0]]
    ninja("-k", "0", *(command[command.index("-o") + 1] for command in commands))

    needed = {path(command[-1]) for command in commands}
    for line in ninja("-t", "deps").splitlines():
        if line.startswith("    "):
            needed.add(path(line.strip()))
    needed = {file: ours(file) for file in needed if ours(file)}

    groups = {}
    for command in commands:
        flags = []
        for flag in command[1:]:
            if flag.startswith("-D"):
                if re.sub("-DHAVE_|=.*", "", flag) in NOT_THERE:
                    continue
                flags.append(flag)
            elif flag.startswith("-I") and (name := ours(path(flag[2:]))):
                if any(file.startswith(name + "/") for file in needed.values()):
                    flags.append(f"-I{name}")
            elif flag.startswith(("-msse", "-mclflush", "-mpopcnt", "-fno-rtti", "-fno-exc")):
                flags.append(flag)
        file = needed[path(command[-1])]
        groups.setdefault(tuple(dict.fromkeys(flags + THERE)), []).append(file)
    with open(HERE / "files.txt", "w") as out:
        for flags, files in sorted(groups.items(), key=lambda group: sorted(group[1])):
            print(*flags, sep="\n", file=out)
            print(*(f"  {file}" for file in sorted(files)), sep="\n", file=out)

    shutil.rmtree(HERE / "source", ignore_errors=True)

    def plain(entry):
        entry.mtime = entry.uid = entry.gid = 0
        entry.uname = entry.gname = ""
        entry.mode = 0o644
        return entry

    with tarfile.open(HERE / "generated.tar.xz", "w:xz") as archive:
        for file, name in sorted(needed.items(), key=lambda pair: pair[1]):
            if name.startswith("generated/"):
                archive.add(file, name, filter=plain)
                continue
            (HERE / name).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(file, HERE / name)
    # Programs may use those that Mesa itself doesn't.
    for name in ["EGL", "GLES", "GLES2", "GLES3", "KHR"]:
        to = HERE / "source/include" / name
        shutil.copytree(source / "include" / name, to, dirs_exist_ok=True)
    shutil.copytree(source / "licenses", HERE / "source/licenses")
    shutil.copyfile(source / "docs/license.rst", HERE / "source/license.rst")
    shutil.rmtree(work)


main()
