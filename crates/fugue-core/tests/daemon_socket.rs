use std::sync::Arc;
use std::time::{Duration, Instant};

use fugue_core::{Daemon, server, store::Store};
use fugue_protocol::{
    Call, CheckParams, Outcome, Request, Response, Screen, SendParams, SpawnParams, Target,
    TerminalInfo, TerminalStatus,
};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};

struct Conn {
    r: BufReader<OwnedReadHalf>,
    w: OwnedWriteHalf,
    id: u64,
}

impl Conn {
    async fn call(&mut self, call: Call) -> Result<Value, String> {
        self.id += 1;
        let mut line = serde_json::to_vec(&Request { id: self.id, call }).unwrap();
        line.push(b'\n');
        self.w.write_all(&line).await.unwrap();
        let mut buf = String::new();
        self.r.read_line(&mut buf).await.unwrap();
        let resp: Response = serde_json::from_str(&buf).unwrap();
        assert_eq!(resp.id, self.id);
        match resp.outcome {
            Outcome::Result(v) => Ok(v),
            Outcome::Error(e) => Err(e.message),
        }
    }

    async fn wait_for(&mut self, target: &str, needle: &str) -> String {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let v = self
                .call(Call::Check(CheckParams {
                    target: target.into(),
                    lines: None,
                }))
                .await
                .unwrap();
            let screen: Screen = serde_json::from_value(v).unwrap();
            if screen.text.contains(needle) {
                return screen.text;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {needle:?}; screen:\n{}",
                screen.text
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

async fn start_daemon() -> (tempfile::TempDir, Conn) {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("run/fugue.sock");
    let daemon = Arc::new(Daemon::new(sock.clone(), None, Store::in_memory().unwrap()));
    let listener = server::bind(&sock).await.unwrap();
    tokio::spawn(server::serve(listener, daemon));
    let (r, w) = UnixStream::connect(&sock).await.unwrap().into_split();
    (
        dir,
        Conn {
            r: BufReader::new(r),
            w,
            id: 0,
        },
    )
}

fn spawn_call(name: &str, cmd: &[&str], cwd: &std::path::Path) -> Call {
    Call::Spawn(SpawnParams {
        name: name.into(),
        command: cmd.iter().map(|s| s.to_string()).collect(),
        cwd: Some(cwd.to_path_buf()),
        size: None,
    })
}

#[tokio::test]
async fn spawn_check_send_kill() {
    let (dir, mut c) = start_daemon().await;

    let script = r#"echo "me=$FUGUE_TERMINAL_NAME"; while read l; do echo "got:$l"; done"#;
    let info: TerminalInfo = serde_json::from_value(
        c.call(spawn_call("Bach", &["sh", "-c", script], dir.path()))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(info.name, "Bach");
    assert_eq!(info.status, TerminalStatus::Running);

    c.wait_for("Bach", "me=Bach").await;

    c.call(Call::Send(SendParams {
        target: "Bach".into(),
        data: b"ola\r".to_vec(),
    }))
    .await
    .unwrap();
    c.wait_for("Bach", "got:ola").await;

    let v = c
        .call(Call::Check(CheckParams {
            target: info.id.clone(),
            lines: Some(1),
        }))
        .await
        .unwrap();
    let screen: Screen = serde_json::from_value(v).unwrap();
    assert_eq!(screen.text, "got:ola");

    c.call(Call::Kill(Target {
        target: "Bach".into(),
    }))
    .await
    .unwrap();
    let list: Vec<TerminalInfo> =
        serde_json::from_value(c.call(Call::List).await.unwrap()).unwrap();
    assert!(list.is_empty());
}

#[tokio::test]
async fn names_are_made_unique_and_exit_is_reported() {
    let (dir, mut c) = start_daemon().await;
    c.call(spawn_call("Fuga", &["true"], dir.path()))
        .await
        .unwrap();
    let second: TerminalInfo = serde_json::from_value(
        c.call(spawn_call("Fuga", &["true"], dir.path()))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(second.name, "Fuga (2)");

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let list: Vec<TerminalInfo> =
            serde_json::from_value(c.call(Call::List).await.unwrap()).unwrap();
        if list
            .iter()
            .all(|t| t.status == TerminalStatus::Exited { code: Some(0) })
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "terminals never reported exit: {list:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn errors_are_reported_not_fatal() {
    let (dir, mut c) = start_daemon().await;
    let e = c
        .call(Call::Check(CheckParams {
            target: "nobody".into(),
            lines: None,
        }))
        .await;
    assert!(e.unwrap_err().contains("nobody"));

    let e = c
        .call(spawn_call("x", &["true"], &dir.path().join("missing")))
        .await;
    assert!(e.unwrap_err().contains("not a directory"));

    let e = c
        .call(spawn_call("x", &["/definitely/not/a/program"], dir.path()))
        .await;
    assert!(e.is_err());

    c.w.write_all(b"{not json}\n").await.unwrap();
    let mut buf = String::new();
    c.r.read_line(&mut buf).await.unwrap();
    assert!(buf.contains("bad_request"), "{buf}");
    c.call(Call::Hello).await.unwrap();
}

#[tokio::test]
async fn second_daemon_on_same_socket_is_refused() {
    let (dir, _c) = start_daemon().await;
    let err = server::bind(&dir.path().join("run/fugue.sock"))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("already listening"), "{err}");
}
