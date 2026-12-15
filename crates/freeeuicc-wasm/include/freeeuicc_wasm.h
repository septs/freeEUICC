#ifndef FREEEUICC_WASM_H
#define FREEEUICC_WASM_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Allocate zero-initialized memory in the module. Pass the original allocation
 * size to freeeuicc_free; for RPC responses, include the terminating NUL. */
uint8_t *freeeuicc_alloc(uint32_t size);
void freeeuicc_free(uint8_t *buffer, uint32_t size);

/* JSON-RPC 2.0 convenience interface. Init is idempotent. Requests must be
 * NUL-terminated UTF-8 JSON. Responses are NUL-terminated module allocations.
 * Only single requests with an id are supported; notifications and batch
 * requests are rejected. JSON-RPC errors are returned in the response; a
 * nonzero C status indicates an ABI failure. */
int32_t freeeuicc_rpc_init(void);
int32_t freeeuicc_rpc_invoke(const char *request, char **response);

#ifdef __cplusplus
}
#endif

#endif