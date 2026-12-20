//! `rift-shell mcp`: a [Model Context Protocol](https://modelcontextprotocol.io)
//! server over stdio, so Claude and other AI tools can search the cards,
//! build and analyse decks, read or update the collection, and keep track
//! of which storage boxes hold the cards.
//!
//! The transport is newline-delimited JSON-RPC 2.0 on stdin and stdout;
//! anything else the server has to say goes to stderr. It works on the same
//! database as the app (see [`crate::store::Store::new`]).

mod text;
mod tools;

use std::io::{BufRead, Write};

use anyhow::Result;
use serde_json::{Value, json};

use crate::store::Store;

/// Protocol versions this server speaks, newest first. A client asking for
/// one of these gets it; any other gets the newest.
pub const PROTOCOL_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

const INSTRUCTIONS: &str = "rift-shell is a deck builder for the Riftbound trading card game. \
Cards are named by their printed code (e.g. OGN-030/298) or by name (e.g. \"Jinx - Demolitionist\"); \
decks by name or id. Constructed rules: 1 champion legend, whose two domains every other card must \
share (Colorless always fits); a main deck of at least 40 cards including a chosen champion (a \
champion unit of the legend's champion); at most 3 copies of a card name, sideboard included \
(runes exempt); at most 3 signature cards, all the legend's champion's; exactly 12 runes and 3 \
battlefields with different names; a sideboard of at most 10 main deck cards; no tokens or banned \
cards. add_cards refuses a copy that would itself break a rule and says why. Energy and power are \
separate costs: energy is generic, power is paid with runes of the card's domain. In card text, \
[2] is an energy cost, [Fury] a rune of that domain, [Any rune] any rune, [Might] might, [Exhaust] \
exhausting the card. Storage boxes (deck boxes, binders) record where owned copies physically are: \
every box together holds no more copies of a printing than are owned, and the rest are unassigned. \
A box may hold a deck, and fill_box then fills it from the unassigned copies.";

/// A JSON-RPC error.
struct RpcError {
    code: i64,
    message: String,
}

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

impl RpcError {
    fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// The server's state: the database it works on.
pub struct Server {
    store: Store,
}

impl Server {
    pub fn new(store: Store) -> Self {
        Self { store }
    }

    /// Handles one parsed message, returning the response to send: none for
    /// a notification or a response.
    pub fn handle(&mut self, msg: &Value) -> Option<Value> {
        if let Value::Array(batch) = msg {
            let out: Vec<Value> = batch.iter().filter_map(|m| self.handle(m)).collect();
            return (!out.is_empty()).then_some(Value::Array(out));
        }
        let id = msg.get("id").cloned();
        let Some(method) = msg.get("method").and_then(Value::as_str) else {
            // A response to something we never sent, or junk.
            return match id {
                Some(id) if msg.get("result").is_none() && msg.get("error").is_none() => Some(
                    error_response(id, RpcError::new(INVALID_REQUEST, "no method")),
                ),
                _ => None,
            };
        };
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let result = self.dispatch(method, &params);
        // Notifications (no id) get no reply, even when they fail.
        let id = id?;
        Some(match result {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err(e) => error_response(id, e),
        })
    }

    /// Handles one line of input, returning the line to write back.
    pub fn handle_line(&mut self, line: &str) -> Option<String> {
        let line = line.trim();
        if line.is_empty() {
            return None;
        }
        let response = match serde_json::from_str::<Value>(line) {
            Ok(msg) => self.handle(&msg)?,
            Err(e) => error_response(Value::Null, RpcError::new(PARSE_ERROR, e.to_string())),
        };
        Some(response.to_string())
    }

    fn dispatch(&mut self, method: &str, params: &Value) -> Result<Value, RpcError> {
        match method {
            "initialize" => Ok(initialize(params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": tools::list() })),
            "tools/call" => self.call_tool(params),
            m if m.starts_with("notifications/") => Ok(Value::Null),
            m => Err(RpcError::new(
                METHOD_NOT_FOUND,
                format!("unknown method {m}"),
            )),
        }
    }

    fn call_tool(&mut self, params: &Value) -> Result<Value, RpcError> {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new(INVALID_PARAMS, "tools/call needs a tool name"))?;
        let args = params.get("arguments").cloned().unwrap_or(json!({}));
        if !args.is_object() {
            return Err(RpcError::new(INVALID_PARAMS, "arguments must be an object"));
        }
        match tools::call(&mut self.store, name, &args) {
            Some(Ok(value)) => Ok(json!({
                "content": [{
                    "type": "text",
                    "text": serde_json::to_string_pretty(&value).unwrap_or_default(),
                }],
                "structuredContent": value,
                "isError": false,
            })),
            // A failed call is a result the model can read and act on, not
            // a protocol error.
            Some(Err(e)) => Ok(json!({
                "content": [{ "type": "text", "text": format!("{e:#}") }],
                "isError": true,
            })),
            None => Err(RpcError::new(
                INVALID_PARAMS,
                format!("unknown tool {name}"),
            )),
        }
    }
}

fn initialize(params: &Value) -> Value {
    let asked = params.get("protocolVersion").and_then(Value::as_str);
    let version = asked
        .filter(|v| PROTOCOL_VERSIONS.contains(v))
        .unwrap_or(PROTOCOL_VERSIONS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": {
            "name": "rift-shell",
            "title": "rift-shell",
            "version": env!("CARGO_PKG_VERSION"),
        },
        "instructions": INSTRUCTIONS,
    })
}

fn error_response(id: Value, e: RpcError) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": e.code, "message": e.message },
    })
}

/// Serves MCP on stdin and stdout until stdin closes.
pub fn serve(store: Store) -> Result<()> {
    let mut server = Server::new(store);
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        if let Some(out) = server.handle_line(&line?) {
            writeln!(stdout, "{out}")?;
            stdout.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
