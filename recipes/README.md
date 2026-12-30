# Recipes

A recipe says how to build one program for Minux: where its source is, what it needs, and what it may use. Each is built on its own and kept, so a change to one doesn't build the others again. The recipes here are for every distro, and a distro only lists the ones that it wants.

Minux's own images don't use them yet. `cargo xtask base` still brings its own nano and tree, and builds the desktops in its own way.

```sh
cargo xtask recipes nano tree                    # builds these two, in target/recipes
cargo xtask recipes --list programs --to build   # everything in the file `programs`, for an image
```

The file has one name in each line, and comments after a `#`. In the `Containerfile` of the distro, `COPY build /usr` adds the result. `build` has to be new or empty. With `--recipes DIRECTORY`, a distro brings recipes of its own, and one with the same name as one here replaces it. The computer needs `make`, and `tic` and `infocmp` for ncurses, which come with ncurses.

The idea is from [Redox's cookbook](https://gitlab.redox-os.org/redox-os/cookbook), but none of its code or recipes.

## Add a program

Make `recipes/NAME/recipe.toml`:

```toml
version = "2.3.2"
license = "GPL-2.0-or-later"
license-files = ["LICENSE"]                     # from its source, for /usr/share/licenses
install = ["bin/tree"]                          # what the system gets, below /usr

[source]
urls = ["https://example.com/tree-{version}.tar.gz"] # more than one: the first that works
sha256 = "..."

[build]
with = "configure"                              # or cargo, or script
depends = ["ncurses"]                           # other recipes with libraries for it
options = ["--disable-nls"]                     # for `configure` or Cargo
```

Then run `cargo xtask recipes NAME` until it builds. If it doesn't, you see the end of `target/recipes/NAME/log`.

| File | What it is |
| --- | --- |
| `recipe.toml` | See above. A library is a recipe without `install` |
| `COMMAND.needs` | What a command may use. Each command in `install` must have one, because a program in `/usr/bin` gets that without a question. `console` and `memory` are usual, and [Permissions](../README.md#permissions) has the rest |
| `*.patch` | Our changes to its source, in the order of their names. Keep them few: if Minux lacks something that other programs want too, it belongs in Minux |

`with` says what happens:

- `configure` runs `./configure`, `make` and `make install`.
- `cargo` builds the commands in `install` with Minux's Rust, and exactly the crates in its `Cargo.lock`.
- `script` runs the commands in `script`, for everything else. They install into `$ROOT/usr`, and `$CC`, `$CXX` and `$AR` are the compiler for Minux.

CMake and Meson aren't there yet. They come with the first program that needs them.

[Alpine's recipes](https://gitlab.alpinelinux.org/alpine/aports) are good to look up what a program needs, because Alpine also builds against musl, which Minux's C library is close to.

## What gets built again

`target/recipes/NAME/key` lists what the last build was made from, and the builder says what changed.

| Change | What gets built |
| --- | --- |
| A recipe or a patch | Only that program, and those that depend on it |
| `install`, `license-files` or a `.needs` file | Nothing. They only get copied |
| Only the code of Minux's libraries, such as its C library | Nothing is compiled, but every program is linked again, because it has them inside |
| Minux's compiler or its headers | Everything |

A build sees Minux's sysroot and what is in `depends`, and no library or setting of your computer. So if a library is missing in `depends`, the build fails on every computer, and not only on some. Tools such as `make` and `sh` are still your computer's.
