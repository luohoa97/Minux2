project('hello', 'c', default_options: ['warning_level=2', 'buildtype=release'])
executable('hello', 'hello.c', dependencies: meson.get_compiler('c').find_library('m'))
