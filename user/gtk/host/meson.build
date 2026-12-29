# Only for the programs of GLib that run on the computer that builds Minux, so that nobody
# has to install these.
project('for-glib', 'c', version: '3.8.3')
pkgconfig = import('pkgconfig')

ffi = static_library('ffi', 'ffi.c', install: true)
install_headers('ffi.h')
pkgconfig.generate(ffi, name: 'libffi', description: 'A stand-in for libffi')

zlib = meson.project_source_root() / '../../zlib/source'
files = []
foreach name : [
  'adler32', 'compress', 'crc32', 'deflate', 'gzclose', 'gzlib', 'gzread', 'gzwrite',
  'inffast', 'inflate', 'inftrees', 'trees', 'uncompr', 'zutil',
]
  files += zlib / name + '.c'
endforeach
z = static_library('z', files, c_args: ['-DHAVE_UNISTD_H'], install: true)
install_headers(zlib / 'zlib.h', zlib / 'zconf.h')
pkgconfig.generate(z, name: 'zlib', description: 'zlib', version: '1.3.1')
