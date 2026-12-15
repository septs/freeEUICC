# `freeeuicc-wasm`

`freeeuicc-wasm` builds the freeEUICC card as a WebAssembly module for hosts that can load and call a WebAssembly C ABI.
It targets `wasm32-unknown-unknown` and exposes a JSON-RPC 2.0 interface without `wasm-bindgen` JavaScript glue.

## Build

Install the Rust target if needed:

```sh
rustup target add wasm32-unknown-unknown
```

Build an optimized module with debug symbols and assertions, or a size-optimized
release module:

```sh
cargo build -p freeeuicc-wasm --target wasm32-unknown-unknown --profile wasm-debug
cargo build -p freeeuicc-wasm --target wasm32-unknown-unknown --profile wasm-release
```

The output is `target/wasm32-unknown-unknown/wasm-debug/freeeuicc_wasm.wasm` or
`target/wasm32-unknown-unknown/wasm-release/freeeuicc_wasm.wasm`, respectively.

## C ABI and JSON-RPC

The module exports `freeeuicc_alloc`, `freeeuicc_free`, `freeeuicc_rpc_init` and `freeeuicc_rpc_invoke`. Their
declarations are in [`include/freeeuicc_wasm.h`](include/freeeuicc_wasm.h). Initialize before invoking requests;
`init` is idempotent.

Use the exported `freeeuicc_alloc` and `freeeuicc_free` to allocate and release buffers in module memory; pass the
original allocation size to `freeeuicc_free`. Pass a NUL-terminated UTF-8 JSON-RPC 2.0 request to
`freeeuicc_rpc_invoke`. The module allocates the NUL-terminated response; release it with `freeeuicc_free`, using the
response length including the NUL terminator. Only single requests with an `id` are supported; notifications and
batch requests are rejected as invalid requests. A nonzero C status indicates an ABI failure; JSON-RPC errors are
returned in the response.

Available methods:

| Method                                      | Parameters / result                                                             |
|---------------------------------------------|---------------------------------------------------------------------------------|
| `card.eid`, `card.atr`                      | Return hexadecimal strings.                                                     |
| `card.reset`                                | `interface`: 0 terminal, 1 host A, or 2 host B.                                 |
| `card.power_off`, `card.tick`, `card.flush` | No parameters.                                                                  |
| `card.transceive`                           | `interface` as above and hexadecimal `command`; returns a hexadecimal response. |
| `card.snapshot_backup`                      | Returns a hexadecimal snapshot.                                                 |
| `card.snapshot_restore`                     | `snapshot`: hexadecimal snapshot to restore.                                    |
| `card.issue_identity`                       | Issues and returns an EID.                                                      |
| `platform.take_logs`                        | Returns and clears the buffered logs.                                           |
| `platform.seed_random`                      | `seed`: unsigned 32-bit integer.                                                |
| `platform.set_log_level`                    | `level`: numeric log level.                                                     |
| `identity.eid_valid`                        | `eid`: EID string; returns a boolean.                                           |

The seeded random-number generator is deterministic and not cryptographically secure; this module is intended for
testing. Set a seed with `platform.seed_random` before operations that require randomness. Snapshots contain persistent
card state, not the random seed.
