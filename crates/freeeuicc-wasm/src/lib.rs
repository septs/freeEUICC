//! JSON-RPC C ABI for the WebAssembly module.
//!
//! The seeded LCG is deterministic and is not cryptographically secure; use
//! this wrapper for tests only. Use `platform.seed_random` before operations
//! that need randomness. Interface numbers are 0 (terminal), 1 (host A), and
//! 2 (host B). Snapshots contain persistent card state, not the random seed.

mod helpers;
#[path = "../../freeeuicc-host/src/identity.rs"]
mod identity;
mod platform;
mod rpc_serve;

use core::{ffi::c_char, ptr};
use freeeuicc::transport::apdu::RESPONSE_MAX;
use freeeuicc::{Config, Euicc};
use helpers::{hex_decode, hex_encode, rpc_interface, rpc_u32};
use rpc_serve::{RPCError, RPCServer};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::ffi::CStr;
use std::sync::OnceLock;

const INVALID_ARGUMENT: i32 = -1;
const OPERATION_FAILED: i32 = -4;
const LENGTH_OVERFLOW: i32 = -5;

thread_local! {
    static RPC_CARD: RefCell<Option<Euicc>> = const { RefCell::new(None) };
}

static RPC_SERVER: OnceLock<RPCServer<Euicc>> = OnceLock::new();

/// Allocate a zero-initialized buffer in the module's linear memory.
#[no_mangle]
pub extern "C" fn freeeuicc_alloc(size: u32) -> *mut u8 {
    if size == 0 {
        return ptr::null_mut();
    }
    let mut buffer = Vec::new();
    if buffer.try_reserve_exact(size as usize).is_err() {
        return ptr::null_mut();
    }
    buffer.resize(size as usize, 0);
    Box::into_raw(buffer.into_boxed_slice()) as *mut u8
}

/// Release a buffer allocated by `freeeuicc_alloc` or returned by `freeeuicc_rpc_invoke`.
///
/// # Safety
/// `buffer` must be null or a pointer returned by this module's allocator, and
/// `size` must match the allocation size.
#[no_mangle]
pub unsafe extern "C" fn freeeuicc_free(buffer: *mut u8, size: u32) {
    if !buffer.is_null() && size != 0 {
        let slice = ptr::slice_from_raw_parts_mut(buffer, size as usize);
        drop(unsafe { Box::from_raw(slice) });
    }
}

/// Initialize the JSON-RPC interface and create its card if necessary.
/// Repeated calls leave an existing card untouched.
#[no_mangle]
pub extern "C" fn freeeuicc_rpc_init() -> i32 {
    platform::install();
    RPC_SERVER.get_or_init(create_rpc_server);
    RPC_CARD.with(|card| {
        let mut card = card.borrow_mut();
        if card.is_none() {
            *card = Some(Euicc::new(Config::default()));
        }
    });
    0
}

/// Process a null-terminated JSON-RPC 2.0 request and allocate its response.
/// Release a non-null response using `freeeuicc_free`, passing its byte
/// length including the terminating NUL. Notifications return an empty string.
///
/// # Safety
/// `request` must point to a readable, NUL-terminated UTF-8 string and
/// `response` must point to writable storage for one pointer.
#[no_mangle]
pub unsafe extern "C" fn freeeuicc_rpc_invoke(request: *const c_char, response: *mut *mut c_char) -> i32 {
    if response.is_null() {
        return INVALID_ARGUMENT;
    }
    unsafe { response.write(ptr::null_mut()) };
    if request.is_null() {
        return INVALID_ARGUMENT;
    }

    RPC_CARD.with(|rpc_card| {
        let mut card = rpc_card.borrow_mut();
        let Some(card) = card.as_mut() else {
            return OPERATION_FAILED;
        };
        let request = unsafe { CStr::from_ptr(request) }.to_bytes();
        let Some(server) = RPC_SERVER.get() else {
            return OPERATION_FAILED;
        };
        let response_text = server.process(request, card);
        let Ok(size) = u32::try_from(response_text.len().saturating_add(1)) else {
            return LENGTH_OVERFLOW;
        };
        let buffer = freeeuicc_alloc(size);
        if buffer.is_null() {
            return OPERATION_FAILED;
        }
        unsafe {
            ptr::copy_nonoverlapping(response_text.as_ptr(), buffer, response_text.len());
            buffer.add(response_text.len()).write(0);
            response.write(buffer.cast());
        }
        0
    })
}

fn create_rpc_server() -> RPCServer<Euicc> {
    let mut server: RPCServer<Euicc> = RPCServer::new();
    server.register("card.eid", |_, card| Ok(json!(hex_encode(&card.eid()))));
    server.register("card.atr", |_, card| Ok(json!(hex_encode(&card.atr()))));
    server.register("card.reset", |params, card| {
        let interface = rpc_interface(params)?;
        card.reset_interface(interface);
        Ok(Value::Null)
    });
    server.register("card.power_off", |_, card| {
        card.set_terminal_active(false);
        Ok(Value::Null)
    });
    server.register("card.tick", |_, card| {
        card.tick();
        Ok(Value::Null)
    });
    server.register("card.flush", |_, card| {
        card.flush();
        Ok(Value::Null)
    });
    server.register("card.transceive", |params, card| {
        let interface = rpc_interface(params)?;
        let command = params
            .get("command")
            .and_then(Value::as_str)
            .and_then(hex_decode)
            .ok_or(RPCError::new(-32602, "Invalid params"))?;
        let response = card.transceive(interface, &command, RESPONSE_MAX).unwrap_or_else(|| vec![0x6F, 0x00]);
        Ok(json!(hex_encode(&response)))
    });
    server.register("card.snapshot_backup", |_, card| {
        card.flush();
        Ok(json!(hex_encode(&platform::install().snapshot_backup())))
    });
    server.register("card.snapshot_restore", |params, card| {
        let snapshot = params
            .get("snapshot")
            .and_then(Value::as_str)
            .and_then(hex_decode)
            .ok_or(RPCError::new(-32602, "Invalid params"))?;
        platform::install().snapshot_restore(&snapshot).map_err(|_| RPCError::new(-32602, "Invalid params"))?;
        *card = Euicc::new(Config::default());
        Ok(Value::Null)
    });
    server.register("card.issue_identity", |_, card| {
        identity::issue(card).map(|eid| json!(eid)).map_err(|_| RPCError::new(-32000, "Identity issuance failed"))
    });
    server.register("platform.take_logs", |_, _| {
        Ok(json!(platform::install().take_logs_with_capacity(usize::MAX).unwrap_or_default()))
    });
    server.register("platform.seed_random", |params, _| {
        let seed = rpc_u32(params, "seed")?;
        platform::install().set_random_seed(seed);
        Ok(Value::Null)
    });
    server.register("platform.set_log_level", |params, _| {
        let level = u8::try_from(rpc_u32(params, "level")?).map_err(|_| RPCError::new(-32602, "Invalid params"))?;
        let level = freeeuicc::platform::Level::try_from(level).map_err(|_| RPCError::new(-32602, "Invalid params"))?;
        platform::install().set_log_level(level);
        Ok(Value::Null)
    });
    server.register("identity.eid_valid", |params, _| {
        let eid = params.get("eid").and_then(Value::as_str).ok_or(RPCError::new(-32602, "Invalid params"))?;
        Ok(json!(identity::eid_valid(eid)))
    });
    server
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    fn rpc_call(request: &str) -> String {
        let request = CString::new(request).unwrap();
        let mut response = ptr::null_mut();
        assert_eq!(unsafe { freeeuicc_rpc_invoke(request.as_ptr(), &mut response) }, 0);
        assert!(!response.is_null());
        let text = unsafe { CStr::from_ptr(response) }.to_string_lossy().into_owned();
        unsafe { freeeuicc_free(response.cast(), (text.len() + 1) as u32) };
        text
    }

    #[test]
    fn exported_allocator_allocates_and_releases_buffers() {
        assert!(freeeuicc_alloc(0).is_null());

        let buffer = freeeuicc_alloc(4);
        assert!(!buffer.is_null());
        assert_eq!(unsafe { core::slice::from_raw_parts(buffer, 4) }, &[0; 4]);
        unsafe { freeeuicc_free(buffer, 4) };
    }

    #[test]
    fn json_rpc_supports_calls_and_rejects_batch_and_notifications() {
        assert_eq!(freeeuicc_rpc_init(), 0);

        let eid: Value = serde_json::from_str(&rpc_call(r#"{"jsonrpc":"2.0","method":"card.eid","id":1}"#)).unwrap();
        assert_eq!(eid["id"], 1);
        assert_eq!(eid["result"].as_str().unwrap().len(), 32);

        let snapshot: Value =
            serde_json::from_str(&rpc_call(r#"{"jsonrpc":"2.0","method":"card.snapshot_backup","id":2}"#)).unwrap();
        let snapshot = snapshot["result"].as_str().unwrap();
        let restore_request = json!({
            "jsonrpc": "2.0",
            "method": "card.snapshot_restore",
            "params": {"snapshot": snapshot},
            "id": 3
        })
        .to_string();
        let restored: Value = serde_json::from_str(&rpc_call(&restore_request)).unwrap();
        assert!(restored.get("error").is_none());
        assert_eq!(restored["result"], Value::Null);

        let invalid_snapshot: Value = serde_json::from_str(&rpc_call(
            r#"{"jsonrpc":"2.0","method":"card.snapshot_restore","params":{"snapshot":"00"},"id":4}"#,
        ))
        .unwrap();
        assert_eq!(invalid_snapshot["error"]["code"], -32602);

        let unknown: Value =
            serde_json::from_str(&rpc_call(r#"{"jsonrpc":"2.0","method":"no.such.method","id":"x"}"#)).unwrap();
        assert_eq!(unknown["error"]["code"], -32601);

        let invalid: Value = serde_json::from_str(&rpc_call(r#"{"method":"card.eid","id":9}"#)).unwrap();
        assert_eq!(invalid["error"]["code"], -32600);
        assert!(invalid["id"].is_null());

        let batch: Value = serde_json::from_str(&rpc_call(
            r#"[{"jsonrpc":"2.0","method":"card.tick","id":2},{"jsonrpc":"2.0","method":"card.flush","id":3}]"#,
        ))
        .unwrap();
        assert_eq!(batch["error"]["code"], -32600);

        let notification: Value = serde_json::from_str(&rpc_call(r#"{"jsonrpc":"2.0","method":"card.tick"}"#)).unwrap();
        assert_eq!(notification["error"]["code"], -32600);
        let parse_error: Value = serde_json::from_str(&rpc_call("{")).unwrap();
        assert_eq!(parse_error["error"]["code"], -32700);
    }
}
