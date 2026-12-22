//! Talks to the real server program over stdio, the way an MCP client does.
//! Nothing here goes to the network.

use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

use serde_json::{Value, json};

struct Client {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    cache: std::path::PathBuf,
}

impl Client {
    fn start(name: &str) -> Self {
        let cache = std::env::temp_dir().join(format!(
            "syllabreel-mcp-{name}-{}.sqlite",
            std::process::id()
        ));
        let mut child = Command::new(env!("CARGO_BIN_EXE_syllabreel-mcp"))
            .env("SYLLABREEL_CACHE", &cache)
            .env_remove("YOUTUBE_API_KEY")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut client = Client {
            input: child.stdin.take(),
            output: BufReader::new(child.stdout.take().unwrap()),
            child,
            cache,
        };
        client.send(&json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}}}));
        assert_eq!(
            client.receive()["result"]["serverInfo"]["name"],
            "syllabreel"
        );
        client.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        client
    }

    fn send(&mut self, message: &Value) {
        writeln!(self.input.as_mut().unwrap(), "{message}").unwrap();
    }

    fn receive(&mut self) -> Value {
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    fn call(&mut self, id: u32, tool: &str, arguments: Value) {
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": tool, "arguments": arguments}}));
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        // Closing its input ends the server.
        self.input.take();
        let _ = self.child.wait();
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", self.cache.display()));
        }
    }
}

#[test]
fn offers_the_three_tools() {
    let mut client = Client::start("tools");
    client.send(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}));
    let answer = client.receive();
    let mut names: Vec<&str> = answer["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["find_videos", "plan", "rank_and_dedupe"]);
}

#[test]
fn mistakes_come_back_as_readable_tool_errors() {
    let mut client = Client::start("errors");
    // Two calls at once on a new cache.
    client.call(
        1,
        "plan",
        json!({"run_id": "run-0", "exam_date": "2027-01-05", "hours_per_day": 1}),
    );
    client.call(2, "rank_and_dedupe", json!({"topics": []}));
    let mut answers = [client.receive(), client.receive()];
    answers.sort_by_key(|a| a["id"].as_u64());
    for (answer, expected) in answers.iter().zip(["no run run-0", "no topics found"]) {
        assert_eq!(answer["result"]["isError"], true, "{answer}");
        assert!(
            answer["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains(expected),
            "{answer}"
        );
    }
}
