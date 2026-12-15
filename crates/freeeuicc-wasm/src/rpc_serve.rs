use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

pub(crate) type MethodHandler<C> = fn(&Map<String, Value>, &mut C) -> Result<Value, RPCError>;

pub(crate) struct RPCServer<C> {
    methods: BTreeMap<&'static str, MethodHandler<C>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct RPCError {
    code: i32,
    message: &'static str,
}

impl RPCError {
    pub(crate) const fn new(code: i32, message: &'static str) -> Self {
        Self { code, message }
    }
}

impl<C> RPCServer<C> {
    pub(crate) fn new() -> Self {
        Self { methods: BTreeMap::new() }
    }

    pub(crate) fn register(&mut self, method: &'static str, handler: MethodHandler<C>) {
        self.methods.insert(method, handler);
    }

    pub(crate) fn process(&self, request: &[u8], context: &mut C) -> String {
        let response = match serde_json::from_slice::<Value>(request) {
            Ok(request) => self.process_value(&request, context),
            Err(_) => rpc_error(Value::Null, -32700, "Parse error"),
        };
        response.to_string()
    }

    fn process_value(&self, request: &Value, context: &mut C) -> Value {
        if request.is_array() {
            return rpc_error(Value::Null, -32600, "Invalid Request");
        }
        self.process_one(request, context)
    }

    fn process_one(&self, request: &Value, context: &mut C) -> Value {
        let Some(request) = request.as_object() else {
            return rpc_error(Value::Null, -32600, "Invalid Request");
        };
        let Some(id) = request.get("id") else {
            return rpc_error(Value::Null, -32600, "Invalid Request");
        };
        let valid_id = id.is_null() || id.is_string() || id.is_number();
        let Some(method) = request.get("method").and_then(Value::as_str) else {
            return rpc_error(Value::Null, -32600, "Invalid Request");
        };
        let valid_params = request.get("params").is_none_or(|params| params.is_object() || params.is_array());
        if request.get("jsonrpc").and_then(Value::as_str) != Some("2.0") || !valid_id || !valid_params {
            return rpc_error(Value::Null, -32600, "Invalid Request");
        }

        let empty_params = Map::new();
        let params = match request.get("params") {
            Some(Value::Object(params)) => params,
            Some(_) | None => &empty_params,
        };
        let result = match self.methods.get(method) {
            Some(handler) => handler(params, context),
            None => Err(RPCError::new(-32601, "Method not found")),
        };
        match result {
            Ok(result) => json!({"jsonrpc": "2.0", "result": result, "id": id}),
            Err(error) => rpc_error(id.clone(), error.code, error.message),
        }
    }
}

fn rpc_error(id: Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "error": {"code": code, "message": message}, "id": id})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn increment(_params: &Map<String, Value>, count: &mut u32) -> Result<Value, RPCError> {
        *count += 1;
        Ok(json!(*count))
    }

    #[test]
    fn registry_dispatches_calls_and_rejects_notifications_and_batches() {
        let mut server = RPCServer::new();
        server.register("counter.increment", increment);
        let mut count = 0;

        let response = server.process(br#"{"jsonrpc":"2.0","method":"counter.increment","id":1}"#, &mut count);
        let response: Value = serde_json::from_str(&response).unwrap();
        assert_eq!(response["result"], 1);

        let notification = server.process(br#"{"jsonrpc":"2.0","method":"counter.increment"}"#, &mut count);
        let notification: Value = serde_json::from_str(&notification).unwrap();
        assert_eq!(notification["error"]["code"], -32600);

        let batch = server.process(br#"[{"jsonrpc":"2.0","method":"counter.increment","id":2}]"#, &mut count);
        let batch: Value = serde_json::from_str(&batch).unwrap();
        assert_eq!(batch["error"]["code"], -32600);
        assert_eq!(count, 1);
    }
}
