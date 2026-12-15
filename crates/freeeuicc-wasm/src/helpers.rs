use crate::rpc_serve::RPCError;
use freeeuicc::transport::Interface;
use serde_json::{Map, Value};

fn parse_interface(interface: u8) -> Option<Interface> {
    Interface::from_index(usize::from(interface))
}

pub(super) fn rpc_interface(params: &Map<String, Value>) -> Result<Interface, RPCError> {
    let interface = u8::try_from(rpc_u32(params, "interface")?).map_err(|_| RPCError::new(-32602, "Invalid params"))?;
    parse_interface(interface).ok_or(RPCError::new(-32602, "Invalid params"))
}

pub(super) fn rpc_u32(params: &Map<String, Value>, name: &str) -> Result<u32, RPCError> {
    params
        .get(name)
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .ok_or(RPCError::new(-32602, "Invalid params"))
}

pub(super) fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(bytes.len().saturating_mul(2));
    for byte in bytes {
        encoded.push(HEX[usize::from(byte >> 4)] as char);
        encoded.push(HEX[usize::from(byte & 0x0F)] as char);
    }
    encoded
}

pub(super) fn hex_decode(encoded: &str) -> Option<Vec<u8>> {
    fn digit(byte: u8) -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    }

    if encoded.len() % 2 != 0 {
        return None;
    }
    encoded.as_bytes().chunks_exact(2).map(|pair| Some((digit(pair[0])? << 4) | digit(pair[1])?)).collect()
}

#[cfg(test)]
mod tests {
    use super::{hex_decode, hex_encode};

    #[test]
    fn hex_encoding_round_trips_bytes() {
        let bytes = [0x00, 0x0F, 0xA5, 0xFF];
        let encoded = hex_encode(&bytes);

        assert_eq!(encoded, "000FA5FF");
        assert_eq!(hex_decode(&encoded), Some(bytes.to_vec()));
        assert_eq!(hex_decode("a5ff"), Some(vec![0xA5, 0xFF]));
    }

    #[test]
    fn hex_decoding_rejects_malformed_input() {
        assert_eq!(hex_decode("ABC"), None);
        assert_eq!(hex_decode("GG"), None);
    }
}
