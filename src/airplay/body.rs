// SPDX-License-Identifier: GPL-3.0-only AND MIT

//! What requests hold, and what is looked for in the answers.

use plist::{Dictionary, Value};

pub fn dict(entries: Vec<(&str, Value)>) -> Dictionary {
    entries
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect()
}

pub fn streams(stream: Dictionary) -> Dictionary {
    let list = Value::Array(vec![Value::Dictionary(stream)]);
    dict(vec![("streams", list)])
}

pub fn port(answer: &Dictionary, name: &str) -> Option<u16> {
    let value = answer.get(name)?;
    let port = value
        .as_unsigned_integer()
        .or_else(|| value.as_signed_integer()?.try_into().ok())?;
    u16::try_from(port).ok().filter(|p| *p != 0)
}

pub fn stream_port(answer: &Dictionary, name: &str) -> Option<u16> {
    let streams = answer.get("streams").and_then(Value::as_array)?;
    streams
        .iter()
        .filter_map(Value::as_dictionary)
        .find_map(|s| port(s, name))
}
