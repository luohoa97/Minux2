/* GLib's own programs never call a function that they only know at run time. */

#include "ffi.h"
#include <stdlib.h>

ffi_type ffi_type_void, ffi_type_uint8, ffi_type_sint8, ffi_type_uint16, ffi_type_sint16;
ffi_type ffi_type_uint32, ffi_type_sint32, ffi_type_uint64, ffi_type_sint64;
ffi_type ffi_type_float, ffi_type_double, ffi_type_pointer;

ffi_status ffi_prep_cif(ffi_cif *cif, ffi_abi abi, unsigned count, ffi_type *result, ffi_type **arguments) {
    abort();
}

void ffi_call(ffi_cif *cif, void (*function)(void), void *result, void **arguments) {
    abort();
}
