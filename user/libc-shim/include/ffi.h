/* Part of Minux's C library. */
#pragma once

#include <stddef.h>

/* What libwayland needs from libffi: calling functions that only take integers and
   pointers, and whose result doesn't matter. */

typedef enum { FFI_DEFAULT_ABI = 2 } ffi_abi;
typedef enum { FFI_OK, FFI_BAD_TYPEDEF, FFI_BAD_ABI } ffi_status;

typedef struct ffi_type {
    size_t size;
    unsigned short alignment;
    unsigned short type;
    struct ffi_type **elements;
} ffi_type;

typedef struct {
    unsigned nargs;
    ffi_type **arg_types;
} ffi_cif;

extern ffi_type ffi_type_void, ffi_type_uint32, ffi_type_sint32, ffi_type_pointer;

#define FFI_FN(function) ((void (*)(void))(function))

ffi_status ffi_prep_cif(ffi_cif *cif, ffi_abi abi, unsigned count, ffi_type *result, ffi_type **arguments);
void ffi_call(ffi_cif *cif, void (*function)(void), void *result, void **arguments);
