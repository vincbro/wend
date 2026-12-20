//! A language server that does what it is told, for the tests of the client.
//!
//! Its one argument is a JSON array of rules, such as
//! `[{"on": "initialize", "do": [{"reply": {"capabilities": {}}}]}]`. When a message with the
//! method `on` comes, each action of `do` is done in order:
//!
//! - `{"reply": result}` answers the message, with its id. `$FILE` in it is the URI of the file
//!   the message is about.
//! - `{"send": message}` sends `message` as it is.
//! - `{"print": text}` writes `text` with no framing, as a server that prints to its output.
//! - `{"sleep": milliseconds}` waits, as a server that is slow to start.
//! - `{"exit": code}` ends the process.
//!
//! Every message it is sent is written down, one per line, in two places: on its error output,
//! which the client passes on as the server's log, for a test to wait for a message while the
//! server runs, and in the file `received` in the folder it runs in, for a test to read once it
//! has ended.

use std::{
    env,
    error::Error,
    fs::File,
    io::{self, Write},
    process::ExitCode,
    thread,
    time::Duration,
};

use serde_json::{Value, json};

// The client's own framing, so the two can't disagree about it
#[path = "../src/lsp/framing.rs"]
mod framing;

fn main() -> Result<ExitCode, Box<dyn Error>> {
    let script = env::args().nth(1).ok_or("the script is the one argument")?;
    let rules: Vec<Value> = serde_json::from_str(&script)?;
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut log = io::stderr().lock();
    let mut received = File::create("received")?;
    while let Some(message) = framing::read(&mut input)? {
        writeln!(received, "{message}")?;
        writeln!(log, "{message}")?;
        let actions = rules
            .iter()
            .filter(|rule| rule["on"].is_string() && rule["on"] == message["method"])
            .filter_map(|rule| rule["do"].as_array())
            .flatten();
        for action in actions {
            if let Some(millis) = action["sleep"].as_u64() {
                thread::sleep(Duration::from_millis(millis));
                continue;
            }
            if let Some(code) = action["exit"].as_u64() {
                return Ok(u8::try_from(code)?.into());
            }
            output.write_all(&bytes_of(action, &message)?)?;
            output.flush()?;
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// What `action` writes, as the answer to `message` when it is one.
fn bytes_of(action: &Value, message: &Value) -> Result<Vec<u8>, String> {
    if let Some(result) = action.get("reply") {
        let uri = message["params"]["textDocument"]["uri"]
            .as_str()
            .unwrap_or_default();
        let result: Value = serde_json::from_str(&result.to_string().replace("$FILE", uri))
            .map_err(|err| err.to_string())?;
        let answer = json!({"jsonrpc": "2.0", "id": message["id"], "result": result});
        return Ok(framing::frame(&answer));
    }
    if let Some(said) = action.get("send") {
        return Ok(framing::frame(said));
    }
    match action["print"].as_str() {
        Some(text) => Ok(text.as_bytes().to_vec()),
        None => Err(format!("unknown action: {action}")),
    }
}
