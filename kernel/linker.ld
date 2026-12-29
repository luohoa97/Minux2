/* Limine maps each PT_LOAD segment with its own permissions, so every
   section group starts on a new page. */
ENTRY(kmain)

PHDRS
{
    text   PT_LOAD FLAGS(5); /* R-X */
    rodata PT_LOAD FLAGS(4); /* R-- */
    data   PT_LOAD FLAGS(6); /* RW- */
}

SECTIONS
{
    . = 0xffffffff80000000;

    __text_start = .;
    .text : { *(.text .text.*) } :text
    __text_end = .;

    . = ALIGN(4K);
    __rodata_start = .;
    .rodata : { *(.rodata .rodata.*) *(.got .got.*) } :rodata
    __rodata_end = .;

    . = ALIGN(4K);
    __data_start = .;
    .data : {
        KEEP(*(.limine_requests_start))
        KEEP(*(.limine_requests))
        KEEP(*(.limine_requests_end))
        *(.data .data.*)
    } :data
    .bss : { *(.bss .bss.*) *(COMMON) } :data
    __data_end = .;

    .symtab : { *(.symtab) }
    .shstrtab : { *(.shstrtab) }
    .strtab : { *(.strtab) }
    /DISCARD/ : { *(.eh_frame*) *(.note .note.*) *(.comment) }
}
