//! An MCP server for distill: it lets an MCP client, such as Claude Code or Claude Desktop,
//! drive the running app. It holds no state and does nothing itself: each tool is one call
//! to the app's control server (the `remote` feature, localhost:15702 or `BRP_PORT`),
//! described by `distill_protocol`'s types, and what the app cannot do, no tool can.
//!
//! MCP over stdio: one JSON-RPC message per line on stdin and stdout. Logs go to stderr.

use std::io::{BufRead, Write};

use serde_json::{Value, json};

mod base64;
mod brp;
mod tools;

/// The protocol version answered when the client asks for none.
const PROTOCOL_VERSION: &str = "2025-06-18";

/// What the client is told about distill when it connects, for the model using the tools.
const INSTRUCTIONS: &str = "\
distill turns a mesh into a signed distance field (SDF), runs a pipeline of shader steps \
over it in order, and shows the result beside the source mesh; it exports the result as a \
mesh or as PNG slices for a resin 3D printer. One object is open at a time: a mesh and its \
pipeline, saved together as a .distill.ron file.

Each step is a WESL script with `fn sdf(p: vec3<f32>, d: f32) -> f32`, run at each point \
`p` of the model in model units, given the distance `d` the steps before left there, \
returning the new distance (negative inside). Its parameters are `override` declarations \
with defaults, such as `override amount: f32 = 0.1;`, set per step with set_value.

Work in a loop: read `status`, change the object with a command tool (`add_step`, \
`set_script`, `set_value`, `open` and the rest), and look with `render`; turn a section on \
with `view` to see inside, such as a shell's wall. A command that changes the object \
answers once its change has run, with the status beside its outcome, so its compile and \
step errors are there. Exports wait for every change before them. Steps are counted from 0.

Sizes are in model units, the mesh's own: read the model's bounds and the grid's voxel size \
in `status` before choosing distances such as a wall's thickness. Details finer than a \
voxel are lost.";

fn main() {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(message) => handle(&message),
            Err(error) => Some(failure(Value::Null, -32700, &error.to_string())),
        };
        if let Some(reply) = reply {
            let written = writeln!(stdout, "{reply}").and_then(|()| stdout.flush());
            if written.is_err() {
                break;
            }
        }
    }
}

/// The answer to one message, or `None` for a notification.
fn handle(message: &Value) -> Option<Value> {
    let id = message.get("id").cloned()?;
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => json!({
            "protocolVersion": params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(PROTOCOL_VERSION),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "distill", "version": env!("CARGO_PKG_VERSION") },
            "instructions": INSTRUCTIONS,
        }),
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools::list() }),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let arguments = params.get("arguments").cloned().unwrap_or(json!({}));
            tools::call(name, arguments)
        }
        _ => return Some(failure(id, -32601, &format!("Unknown method {method}"))),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn failure(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}
