//! Tiny JSON-lines protocol over a unix socket between the CLI/GUI and the daemon.
use crate::config;
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs::OpenOptions,
    io::{BufRead, BufReader, Write},
    os::unix::{net::UnixStream, process::CommandExt},
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    Ping,
    Set { path: String, output: Option<String> },
    Next { output: Option<String> },
    Prev { output: Option<String> },
    Random { output: Option<String> },
    Current,
    Outputs,
    Reload,
    Quit,
}

#[derive(Serialize, Deserialize, Debug, Default, Clone)]
pub struct Response {
    pub ok: bool,
    pub msg: String,
    #[serde(default)]
    pub data: Option<serde_json::Value>,
}

impl Response {
    pub fn ok(msg: impl Into<String>) -> Self {
        Self { ok: true, msg: msg.into(), data: None }
    }
    pub fn err(msg: impl Into<String>) -> Self {
        Self { ok: false, msg: msg.into(), data: None }
    }
    pub fn with_data(mut self, v: serde_json::Value) -> Self {
        self.data = Some(v);
        self
    }
}

pub fn socket_path() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("wally.sock")
}

pub fn log_path() -> PathBuf {
    config::state_dir().join("daemon.log")
}

fn spawn_daemon() -> Result<()> {
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        bail!("WAYLAND_DISPLAY is not set: wally needs a running Wayland session");
    }
    let log = log_path();
    if let Some(p) = log.parent() {
        std::fs::create_dir_all(p)?;
    }
    let out = OpenOptions::new().create(true).append(true).open(&log)?;
    Command::new(std::env::current_exe()?)
        .arg("daemon")
        .stdin(Stdio::null())
        .stdout(Stdio::from(out.try_clone()?))
        .stderr(Stdio::from(out))
        .process_group(0)
        .spawn()
        .context("could not start the wally daemon")?;
    Ok(())
}

fn connect_with_retry() -> Result<UnixStream> {
    let sock = socket_path();
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        match UnixStream::connect(&sock) {
            Ok(s) => return Ok(s),
            Err(e) if Instant::now() >= deadline => {
                return Err(anyhow!(
                    "the wally daemon did not start ({e}); see {}",
                    log_path().display()
                ))
            }
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

/// Send a request. Starts the daemon automatically if it is not running
/// (except for `Quit`).
pub fn send(req: &Request) -> Result<Response> {
    let stream = match UnixStream::connect(socket_path()) {
        Ok(s) => s,
        Err(_) if *req == Request::Quit => bail!("the wally daemon is not running"),
        Err(_) => {
            spawn_daemon()?;
            connect_with_retry()?
        }
    };
    // large wallpapers can take a moment to decode
    stream.set_read_timeout(Some(Duration::from_secs(60)))?;
    let mut w = &stream;
    writeln!(w, "{}", serde_json::to_string(req)?)?;
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line)?;
    if line.trim().is_empty() {
        bail!("the daemon closed the connection without answering");
    }
    Ok(serde_json::from_str(&line)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_json_roundtrip() {
        let reqs = [
            Request::Ping,
            Request::Set { path: "/a b/c.png".into(), output: Some("DP-1".into()) },
            Request::Next { output: None },
            Request::Quit,
        ];
        for r in reqs {
            let s = serde_json::to_string(&r).unwrap();
            assert_eq!(serde_json::from_str::<Request>(&s).unwrap(), r);
        }
        assert_eq!(serde_json::to_string(&Request::Reload).unwrap(), r#"{"cmd":"reload"}"#);
    }

    #[test]
    fn response_roundtrip() {
        let r = Response::ok("hi").with_data(serde_json::json!({"a": 1}));
        let back: Response = serde_json::from_str(&serde_json::to_string(&r).unwrap()).unwrap();
        assert!(back.ok);
        assert_eq!(back.data.unwrap()["a"], 1);
    }
}
