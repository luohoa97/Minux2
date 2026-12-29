/* What libxml2's own build would find on Minux. */
#pragma once

#define HAVE_DECL_GETENTROPY 1
#define HAVE_DECL_GLOB 0
#define HAVE_DECL_MMAP 1
/* No HAVE_FUNC_ATTRIBUTE_DESTRUCTOR: programs just end. */
#define HAVE_STDINT_H 1
#define XML_SYSCONFDIR "/etc"
