"""What fastfetch's CMakeLists.txt makes: its settings, and its texts as C strings."""

import json
import re
import sys
from pathlib import Path

release, to = map(Path, sys.argv[1:])
cmake = (release / "CMakeLists.txt").read_text()


def setting(pattern):
    return re.search(pattern, cmake).group(1)


def c_string(text):
    text = text.removesuffix("\n").replace("\\", "\\\\")
    return '"' + text.replace("\n", "\\n").replace('"', '\\"') + '"'


version = setting(r"project\(fastfetch\s+VERSION (\S+)")
major, minor, patch = version.split(".")
help_text = json.loads((release / "doc/help.json").read_text())
values = {
    "PROJECT_NAME": "fastfetch",
    "PROJECT_VERSION": version,
    "PROJECT_VERSION_MAJOR": major,
    "PROJECT_VERSION_MINOR": minor,
    "PROJECT_VERSION_PATCH": patch,
    "PROJECT_VERSION_TWEAK_NUM": "0",
    "CMAKE_BUILD_TYPE": "Release",
    "PROJECT_HOMEPAGE_URL": setting(r'HOMEPAGE_URL "(.*)"'),
    "PROJECT_DESCRIPTION": setting(r'DESCRIPTION "(.*)"'),
    "PROJECT_LICENSE": setting(r'PROJECT_LICENSE "(.*)"'),
    "TARGET_DIR_USR": "/usr",
    "TARGET_DIR_HOME": "/var/home",
    "TARGET_DIR_ETC": "/etc",
    "CMAKE_INSTALL_SYSCONFDIR": "/etc",
    "DEFAULT_STRUCTURE": setting(r'DEFAULT_STRUCTURE "(.*?)"'),
    "DATATEXT_JSON_HELP": c_string(json.dumps(help_text, separators=(",", ":"))),
}
for name in ["fastfetch_config.h", "fastfetch_datatext.h"]:
    text = (release / "src" / f"{name}.in").read_text()
    text = re.sub(r"@(\w+)@", lambda found: values.get(found[1], ""), text)
    (to / name).write_text(text)

logos = '#pragma once\n#pragma GCC diagnostic ignored "-Wtrigraphs"\n\n'
for file in sorted(release.glob("src/logo/ascii/[a-z_]/*.txt")):
    logos += f"#define FASTFETCH_DATATEXT_LOGO_{file.stem.upper()} {c_string(file.read_text())}\n"
(to / "logo_builtin.h").write_text(logos)
