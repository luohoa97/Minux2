/* The names that Linux has for files over 2 GB. Ours always take 64 bits. */
#pragma once
#include_next <stdio.h>
#define fopen64 fopen
#define ftello64 ftello
#define fseeko64 fseeko
