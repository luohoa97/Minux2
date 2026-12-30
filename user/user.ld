/* Every section group starts on a new page, because the kernel loads each
   PT_LOAD segment with its own permissions. */
ENTRY(_start)

PHDRS
{
    text   PT_LOAD FLAGS(5); /* R-X */
    rodata PT_LOAD FLAGS(4); /* R-- */
    data   PT_LOAD FLAGS(6); /* RW- */
    tls    PT_TLS;           /* for the linker, which counts from its end */
}

SECTIONS
{
    . = 0x400000;
    .text : { *(.text .text.*) } :text
    . = ALIGN(4K);
    .rodata : { *(.rodata .rodata.*) *(.got .got.*) *(.blood_*)
        *(.gcc_except_table .gcc_except_table.*)
        /* What C code wants to run before anything else. `minux-libc` does that. */
        . = ALIGN(8);
        __init_array_start = .;
        /* These numbers are for compilers and their libraries. Shared libraries come next. */
        KEEP(*(SORT_BY_INIT_PRIORITY(.init_array.?) SORT_BY_INIT_PRIORITY(.init_array.??)
            .init_array.100))
        __init_array_libraries = .;
        KEEP(*(SORT_BY_INIT_PRIORITY(.init_array.*) .init_array))
        __init_array_end = .;
    } :rodata
    . = ALIGN(4K);
    /* The first values of thread-local variables. Only programs with `minux-libc` have any. */
    .tdata : { *(.tdata .tdata.*) } :data :tls
    .tbss : { *(.tbss .tbss.*) } :data :tls
    __tls_start = ADDR(.tdata);
    __tls_data_size = SIZEOF(.tdata);
    __tls_end = ADDR(.tbss) + SIZEOF(.tbss);
    __tls_alignment = MAX(MAX(ALIGNOF(.tdata), ALIGNOF(.tbss)), 1);
    .data : { *(.data .data.*) } :data
    .bss : { *(.bss .bss.*) *(COMMON) } :data
    .symtab : { *(.symtab) }
    .shstrtab : { *(.shstrtab) }
    .strtab : { *(.strtab) }
    /DISCARD/ : { *(.eh_frame*) *(.note .note.*) *(.comment) }
}
