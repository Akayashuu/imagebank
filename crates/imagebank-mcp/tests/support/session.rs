//! A bank session driven line by line, for the MCP tests.

use imagebank_core::Bank;
use imagebank_mcp::{AllowedRoots, McpServer};
use serde_json::{Value, json};
use tempfile::TempDir;

#[cfg(test)]
pub(crate) fn session(directory: &TempDir, messages: &[Value]) -> Vec<Value> {
    let input: String = messages
        .iter()
        .map(|message| message.to_string() + "\n")
        .collect();
    raw_session(directory, input.as_bytes())
}

#[cfg(test)]
pub(crate) fn raw_session(directory: &TempDir, input: &[u8]) -> Vec<Value> {
    let bank = Bank::open(directory.path().join("bank")).unwrap();
    let mut output = Vec::new();
    let roots = AllowedRoots::new(vec![directory.path().to_path_buf()]).unwrap();
    McpServer::new(bank, roots).run(input, &mut output).unwrap();
    String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[cfg(test)]
pub(crate) fn call(id: u64, name: &str, arguments: &Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": arguments}})
}

#[cfg(test)]
pub(crate) fn text_of(reply: &Value) -> Value {
    let text = reply["result"]["content"][0]["text"].as_str().unwrap();
    serde_json::from_str(text).unwrap()
}
