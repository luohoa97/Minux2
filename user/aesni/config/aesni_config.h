/* What `aesni.c` needs, and nothing else. */
#pragma once

#define TF_PSA_CRYPTO_CONFIG_VERSION 0x01000000

#define PSA_WANT_ALG_ECB_NO_PADDING 1
#define PSA_WANT_KEY_TYPE_AES 1
#define MBEDTLS_HAVE_ASM
#define MBEDTLS_AESNI_C
