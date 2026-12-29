# On Minux:
#   make CC="clang --config=$(cargo xtask sysroot)/etc/x86_64-unknown-minux.cfg"
CFLAGS ?= -O2 -Wall -Wextra
LDLIBS = -lm

hello: hello.c

clean:
	$(RM) hello
.PHONY: clean
