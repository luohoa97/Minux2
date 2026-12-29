# The program that turns GTK's theme into CSS, for the computer that builds Minux. Its own
# build needs Make or Autotools.
project('sassc', 'c', 'cpp', version: '3.6.6', default_options: ['cpp_std=c++11'])

library = get_option('libsass')
program = get_option('sassc')
list = '''
import pathlib, sys
source = pathlib.Path(sys.argv[1], "src")
names = [*source.glob("*.c*"), *source.glob("memory/*.cpp")]
print("\n".join(sorted(map(str, names))))
'''
python = find_program('python3')
files = run_command(python, '-I', '-c', list, library, check: true).stdout().strip().split('\n')
executable('sassc', files, program / 'sassc.c',
  c_args: ['-isystem', library / 'include', '-DLIBSASS_VERSION="3.6.6"'],
  cpp_args: ['-isystem', library / 'include', '-DLIBSASS_VERSION="3.6.6"'],
  dependencies: dependency('dl', required: false),
  install: true)
