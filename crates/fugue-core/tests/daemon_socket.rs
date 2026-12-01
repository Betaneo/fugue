use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fugue_core::{Daemon, server, store::Store};
use fugue_protocol::{
    Attached, Call, CheckParams, Event, EventKind, Outcome, Request, ResizeParams, Screen,
    SendParams, ServerMessage, SpawnParams, Target, TermSize, TerminalInfo, TerminalStatus,
};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};

struct Conn {
    r: BufReader<OwnedReadHalf>,
    w: OwnedWriteHalf,
    id: u64,
    events: VecDeque<Event>,
}

impl Conn {
    async fn call(&mut self, call: Call) -> Result<Value, String> {
        self.id += 1;
        let mut line = serde_json::to_vec(&Request { id: self.id, call }).unwrap();
        line.push(b'\n');
        self.w.write_all(&line).await.unwrap();
        loop {
            match self.read_message().await {
                ServerMessage::Event(event) => self.events.push_back(event),
                ServerMessage::Response(resp) => {
                    assert_eq!(resp.id, self.id);
                    return match resp.outcome {
                        Outcome::Result(v) => Ok(v),
                        Outcome::Error(e) => Err(e.message),
                    };
                }
            }
        }
    }

    async fn read_message(&mut self) -> ServerMessage {
        let mut buf = String::new();
        let read = tokio::time::timeout(Duration::from_secs(10), self.r.read_line(&mut buf));
        read.await.expect("timed out reading from daemon").unwrap();
        serde_json::from_str(&buf).unwrap_or_else(|e| panic!("bad line {buf:?}: {e}"))
    }

    async fn next_event(&mut self) -> Event {
        if let Some(event) = self.events.pop_front() {
            return event;
        }
        match self.read_message().await {
            ServerMessage::Event(event) => event,
            ServerMessage::Response(resp) => panic!("unexpected response {resp:?}"),
        }
    }

    async fn collect_output_until(&mut self, needle: &str) -> String {
        let mut seen = Vec::new();
        loop {
            match self.next_event().await.kind {
                EventKind::Output { data } => seen.extend_from_slice(&data),
                EventKind::Exited { code } => panic!("exited ({code:?}) before {needle:?}"),
            }
            let text = String::from_utf8_lossy(&seen).into_owned();
            if text.contains(needle) {
                return text;
            }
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
            events: VecDeque::new(),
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

#[tokio::test]
async fn attach_streams_snapshot_then_live_output_then_exit() {
    let (dir, mut c) = start_daemon().await;
    let script = r#"echo ready; while read l; do echo "got:$l"; [ "$l" = bye ] && exit 3; done"#;
    c.call(spawn_call("Ravel", &["sh", "-c", script], dir.path()))
        .await
        .unwrap();
    c.wait_for("Ravel", "ready").await;

    let attached: Attached = serde_json::from_value(
        c.call(Call::Attach(Target {
            target: "Ravel".into(),
        }))
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(attached.info.name, "Ravel");
    assert!(String::from_utf8_lossy(&attached.snapshot).contains("ready"));

    c.call(Call::Send(SendParams {
        target: "Ravel".into(),
        data: b"hello\r".to_vec(),
    }))
    .await
    .unwrap();
    c.collect_output_until("got:hello").await;

    c.call(Call::Send(SendParams {
        target: "Ravel".into(),
        data: b"bye\r".to_vec(),
    }))
    .await
    .unwrap();
    loop {
        let event = c.next_event().await;
        assert_eq!(event.terminal, attached.info.id);
        if let EventKind::Exited { code } = event.kind {
            assert_eq!(code, Some(3));
            break;
        }
    }
}

#[tokio::test]
async fn detach_stops_events() {
    let (dir, mut c) = start_daemon().await;
    let script = r#"while read l; do echo "got:$l"; done"#;
    c.call(spawn_call("Satie", &["sh", "-c", script], dir.path()))
        .await
        .unwrap();
    c.call(Call::Attach(Target {
        target: "Satie".into(),
    }))
    .await
    .unwrap();
    c.call(Call::Detach(Target {
        target: "Satie".into(),
    }))
    .await
    .unwrap();
    c.events.clear();

    c.call(Call::Send(SendParams {
        target: "Satie".into(),
        data: b"quiet\r".to_vec(),
    }))
    .await
    .unwrap();
    c.wait_for("Satie", "got:quiet").await;
    assert!(
        c.events.is_empty(),
        "got events after detach: {:?}",
        c.events
    );
}

#[tokio::test]
async fn resize_changes_the_screen_size() {
    let (dir, mut c) = start_daemon().await;
    c.call(spawn_call(
        "Liszt",
        &["sh", "-c", "stty size; sleep 5"],
        dir.path(),
    ))
    .await
    .unwrap();
    c.call(Call::Resize(ResizeParams {
        target: "Liszt".into(),
        size: TermSize { rows: 30, cols: 90 },
    }))
    .await
    .unwrap();
    let screen: Screen = serde_json::from_value(
        c.call(Call::Check(CheckParams {
            target: "Liszt".into(),
            lines: None,
        }))
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!((screen.rows, screen.cols), (30, 90));

    let zero = c
        .call(Call::Resize(ResizeParams {
            target: "Liszt".into(),
            size: TermSize { rows: 0, cols: 10 },
        }))
        .await;
    assert!(zero.is_err());
}
