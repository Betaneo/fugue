use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fugue_core::{Daemon, DaemonConfig, notes::NoteBook, roles::RoleBook, server, store::Store};
use fugue_protocol::{
    Answer, AskParams, Attached, Call, CheckParams, ConductorParams, Connection, Event, EventKind,
    Link, NoteCreateParams, NoteDeleteParams, NoteEditParams, NoteImportParams, NoteInfo, NoteName,
    NoteReadParams, NoteStackParams, NoteStyleParams, NoteText, NoteWriteParams, Outcome, Peers,
    Request, ResizeParams, RoleAssignParams, RoleDeleteParams, RoleInfo, RoleName, RoleParams,
    Screen, SendParams, ServerMessage, SpawnParams, StackInfo, Target, TermSize, TerminalInfo,
    TerminalStatus,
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
        self.call_as(None, call).await
    }

    async fn send_as(&mut self, caller: Option<&str>, call: Call) {
        self.id += 1;
        let mut line = serde_json::to_vec(&Request {
            id: self.id,
            caller: caller.map(str::to_owned),
            call,
        })
        .unwrap();
        line.push(b'\n');
        self.w.write_all(&line).await.unwrap();
    }

    async fn call_as(&mut self, caller: Option<&str>, call: Call) -> Result<Value, String> {
        self.send_as(caller, call).await;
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
                EventKind::Replaced => panic!("replaced before {needle:?}"),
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
    let roles = RoleBook::open(&dir.path().join("data")).unwrap();
    let notes = NoteBook::open(&dir.path().join("data")).unwrap();
    let config = DaemonConfig {
        socket_path: sock.clone(),
        cli_dir: None,
        shell: "/bin/sh".into(),
    };
    let daemon = Arc::new(Daemon::new(
        config,
        Store::in_memory().unwrap(),
        roles,
        notes,
    ));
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
        role: None,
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

    for name in ["Fuga", "Fuga (2)"] {
        c.call(Call::Send(SendParams {
            target: name.into(),
            data: b"exit 7\r".to_vec(),
        }))
        .await
        .unwrap();
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let list: Vec<TerminalInfo> =
            serde_json::from_value(c.call(Call::List).await.unwrap()).unwrap();
        if list
            .iter()
            .all(|t| t.status == TerminalStatus::Exited { code: Some(7) })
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

    c.call(spawn_call(
        "Typo",
        &["/definitely/not/a/program"],
        dir.path(),
    ))
    .await
    .expect("a missing program is reported inside the terminal's shell");
    c.wait_for("Typo", "not found").await;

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
async fn binding_keeps_an_existing_directory_and_locks_down_the_socket() {
    use std::os::unix::fs::PermissionsExt;
    let mode =
        |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("shared");
    std::fs::create_dir(&shared).unwrap();
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o755)).unwrap();

    let _listener = server::bind(&shared.join("fugue.sock")).await.unwrap();
    assert_eq!(mode(&shared), 0o755, "an existing directory keeps its mode");
    assert_eq!(mode(&shared.join("fugue.sock")), 0o600);

    let _listener = server::bind(&dir.path().join("fresh/fugue.sock"))
        .await
        .unwrap();
    assert_eq!(mode(&dir.path().join("fresh")), 0o700);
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
    c.collect_output_until("got:bye").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    c.call(Call::Send(SendParams {
        target: "Ravel".into(),
        data: b"exit 3\r".to_vec(),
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

#[tokio::test]
async fn sizes_are_capped_and_agents_resize_only_what_they_reach() {
    let (dir, mut c) = start_daemon().await;
    let a = spawn_info(&mut c, "A", &["sleep", "30"], dir.path()).await;
    spawn_info(&mut c, "B", &["sleep", "30"], dir.path()).await;
    let resize = |target: &str, rows, cols| {
        Call::Resize(ResizeParams {
            target: target.into(),
            size: TermSize { rows, cols },
        })
    };

    for (rows, cols) in [(1_001, 80), (24, 1_001)] {
        let too_big = c.call(resize("B", rows, cols)).await.unwrap_err();
        assert!(too_big.contains("1000"), "{too_big}");
    }
    let too_big = c
        .call(Call::Spawn(SpawnParams {
            name: "Wide".into(),
            command: vec!["sleep".into(), "30".into()],
            cwd: Some(dir.path().to_path_buf()),
            size: Some(TermSize {
                rows: 24,
                cols: 1_001,
            }),
            role: None,
        }))
        .await
        .unwrap_err();
    assert!(too_big.contains("1000"), "{too_big}");

    let refused = c
        .call_as(Some(&a.id), resize("B", 30, 90))
        .await
        .unwrap_err();
    assert!(refused.contains("no connection to `B`"), "{refused}");
    c.call_as(Some(&a.id), resize("A", 30, 90)).await.unwrap();
    c.call(Call::Connect(Link {
        a: "A".into(),
        b: "B".into(),
    }))
    .await
    .unwrap();
    c.call_as(Some(&a.id), resize("B", 30, 90)).await.unwrap();
}

async fn spawn_info(c: &mut Conn, name: &str, cmd: &[&str], cwd: &std::path::Path) -> TerminalInfo {
    serde_json::from_value(c.call(spawn_call(name, cmd, cwd)).await.unwrap()).unwrap()
}

fn ask_call(target: &str, prompt: &str, quiet_ms: u64, timeout_ms: Option<u64>) -> Call {
    Call::Ask(AskParams {
        target: target.into(),
        prompt: prompt.into(),
        quiet_ms: Some(quiet_ms),
        timeout_ms,
    })
}

fn conductor(target: &str, enabled: bool) -> Call {
    Call::SetConductor(ConductorParams {
        target: target.into(),
        enabled,
    })
}

#[tokio::test]
async fn terminals_only_reach_what_they_are_connected_to() {
    let (dir, mut c) = start_daemon().await;
    let a = spawn_info(&mut c, "A", &["sleep", "30"], dir.path()).await;
    spawn_info(&mut c, "B", &["sleep", "30"], dir.path()).await;
    let check_b = || {
        Call::Check(CheckParams {
            target: "B".into(),
            lines: None,
        })
    };

    let refused = c.call_as(Some(&a.id), check_b()).await.unwrap_err();
    assert!(refused.contains("no connection to `B`"), "{refused}");
    c.call_as(
        Some(&a.id),
        Call::Check(CheckParams {
            target: "A".into(),
            lines: None,
        }),
    )
    .await
    .expect("a terminal can always read itself");

    c.call(Call::Connect(Link {
        a: "A".into(),
        b: "B".into(),
    }))
    .await
    .unwrap();
    c.call_as(Some(&a.id), check_b()).await.unwrap();
    let peers: Peers =
        serde_json::from_value(c.call_as(Some(&a.id), Call::Peers).await.unwrap()).unwrap();
    assert_eq!(peers.you.name, "A");
    assert_eq!(
        peers
            .reachable
            .iter()
            .map(|t| t.name.as_str())
            .collect::<Vec<_>>(),
        ["B"]
    );

    c.call(Call::Disconnect(Link {
        a: "B".into(),
        b: "A".into(),
    }))
    .await
    .unwrap();
    assert!(c.call_as(Some(&a.id), check_b()).await.is_err());

    let unknown = c.call_as(Some("ghost"), Call::List).await.unwrap_err();
    assert!(unknown.contains("not known"), "{unknown}");
}

#[tokio::test]
async fn only_a_conductor_recruits_wires_and_dismisses() {
    let (dir, mut c) = start_daemon().await;
    let lead = spawn_info(&mut c, "Lead", &["sleep", "30"], dir.path()).await;
    let lead_id = Some(lead.id.as_str());

    let refused = c
        .call_as(lead_id, spawn_call("Help", &["sleep", "30"], dir.path()))
        .await
        .unwrap_err();
    assert!(refused.contains("not the conductor"), "{refused}");
    assert!(
        c.call_as(lead_id, conductor("Lead", true)).await.is_err(),
        "agents cannot promote themselves"
    );

    let promoted: TerminalInfo =
        serde_json::from_value(c.call(conductor("Lead", true)).await.unwrap()).unwrap();
    assert!(promoted.is_conductor);

    let help: TerminalInfo = serde_json::from_value(
        c.call_as(lead_id, spawn_call("Help", &["sleep", "30"], dir.path()))
            .await
            .unwrap(),
    )
    .unwrap();
    let links: Vec<Connection> =
        serde_json::from_value(c.call(Call::Connections).await.unwrap()).unwrap();
    assert_eq!(links.len(), 1, "a recruit is connected to its conductor");
    assert!([&links[0].a, &links[0].b].contains(&&help.id));

    let own = c
        .call_as(
            lead_id,
            Call::Kill(Target {
                target: "Lead".into(),
            }),
        )
        .await
        .unwrap_err();
    assert!(own.contains("cannot dismiss itself"), "{own}");
    c.call_as(
        lead_id,
        Call::Kill(Target {
            target: "Help".into(),
        }),
    )
    .await
    .unwrap();
    let links: Vec<Connection> =
        serde_json::from_value(c.call(Call::Connections).await.unwrap()).unwrap();
    assert!(links.is_empty(), "dismissing drops the connection");
}

#[tokio::test]
async fn ask_waits_for_silence_and_returns_only_the_answer() {
    let (dir, mut c) = start_daemon().await;
    spawn_info(
        &mut c,
        "Shell",
        &["bash", "--norc", "--noprofile"],
        dir.path(),
    )
    .await;
    c.wait_for("Shell", "$").await;

    let answer: Answer = serde_json::from_value(
        c.call(ask_call("Shell", "sleep 0.4; echo ask-ok", 1_000, None))
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(answer.answer.contains("ask-ok"), "{answer:?}");
    assert!(
        !answer.answer.contains("sleep 0.4"),
        "the echoed prompt is not part of the answer: {answer:?}"
    );
    assert!(
        answer.elapsed_ms >= 1_400,
        "waited for the command and the quiet period: {answer:?}"
    );
    assert!(!answer.timed_out && !answer.exited);
}

#[tokio::test]
async fn ask_keeps_the_start_of_an_answer_taller_than_the_screen() {
    let (dir, mut c) = start_daemon().await;
    spawn_info(
        &mut c,
        "Shell",
        &["bash", "--norc", "--noprofile"],
        dir.path(),
    )
    .await;
    c.wait_for("Shell", "$").await;

    let answer: Answer = serde_json::from_value(
        c.call(ask_call("Shell", "seq 1 200", 1_000, Some(10_000)))
            .await
            .unwrap(),
    )
    .unwrap();
    let expected: Vec<String> = (1..=200).map(|n| n.to_string()).collect();
    let lines: Vec<&str> = answer.answer.lines().take(200).collect();
    assert_eq!(lines, expected, "{}", answer.answer);
    assert!(
        answer.screen.lines().count() <= 40 && !answer.screen.contains("seq 1 200"),
        "the screen stays the visible screen: {}",
        answer.screen
    );
}

#[tokio::test]
async fn ask_types_off_the_runtime_and_its_timeout_covers_a_stuck_write() {
    let (dir, mut c) = start_daemon().await;
    let script = "stty raw -echo; echo deaf; sleep 4";
    spawn_info(&mut c, "Deaf", &["sh", "-c", script], dir.path()).await;
    c.wait_for("Deaf", "deaf").await;
    let mut probe = connect(&dir.path().join("run/fugue.sock")).await;

    let prompt = "x".repeat(256 * 1024);
    let started = Instant::now();
    let (answer, hello_at) =
        tokio::join!(c.call(ask_call("Deaf", &prompt, 300, Some(1_000))), async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            probe.call(Call::Hello).await.unwrap();
            started.elapsed()
        });
    let answered_at = started.elapsed();
    let answer: Answer = serde_json::from_value(answer.unwrap()).unwrap();
    assert!(
        hello_at < Duration::from_millis(1_500),
        "other clients waited for the write: {hello_at:?}"
    );
    assert!(
        answer.timed_out && answered_at < Duration::from_millis(2_500),
        "the timeout did not cover the write: {answered_at:?}"
    );
}

#[tokio::test]
async fn an_ask_left_by_its_caller_keeps_the_turn_but_others_wait_only_until_their_timeout() {
    let (dir, mut c) = start_daemon().await;
    let script =
        "for i in 1 2 3 4 5 6 7 8 9 10; do echo tick; sleep 0.3; done; echo done; sleep 300";
    spawn_info(&mut c, "Ticker", &["sh", "-c", script], dir.path()).await;
    c.wait_for("Ticker", "tick").await;
    let mut first = connect(&dir.path().join("run/fugue.sock")).await;
    first
        .send_as(None, ask_call("Ticker", "first", 1_000, None))
        .await;
    c.wait_for("Ticker", "first").await;
    drop(first);

    let answer: Answer = serde_json::from_value(
        c.call(ask_call("Ticker", "second", 300, Some(1_000)))
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(answer.timed_out && answer.elapsed_ms < 2_000, "{answer:?}");
    assert!(!answer.screen.contains("second"), "{answer:?}");

    let answer: Answer = serde_json::from_value(
        c.call(ask_call("Ticker", "third", 300, Some(9_000)))
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(!answer.timed_out, "{answer:?}");
    let typed = answer
        .screen
        .find("third")
        .expect("the third ask was typed");
    assert!(
        answer.screen.find("done").is_some_and(|done| done < typed),
        "the third ask waited for the first one to finish: {answer:?}"
    );
}

#[tokio::test]
async fn ask_gives_up_at_its_timeout() {
    let (dir, mut c) = start_daemon().await;
    spawn_info(
        &mut c,
        "Chatty",
        &["sh", "-c", "while :; do echo tick; sleep 0.1; done"],
        dir.path(),
    )
    .await;
    c.wait_for("Chatty", "tick").await;
    let answer: Answer = serde_json::from_value(
        c.call(ask_call("Chatty", "hello", 500, Some(800)))
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(answer.timed_out, "{answer:?}");
    assert!(answer.elapsed_ms < 3_000, "{answer:?}");
}

#[tokio::test]
async fn ask_pastes_when_the_program_asks_for_bracketed_paste() {
    let (dir, mut c) = start_daemon().await;
    let script = r"printf '\033[?2004hready\n'; stty -echo -icrnl -icanon; cat -v";
    spawn_info(&mut c, "Paster", &["sh", "-c", script], dir.path()).await;
    c.wait_for("Paster", "ready").await;
    let answer: Answer = serde_json::from_value(
        c.call(ask_call("Paster", "hi", 300, Some(5_000)))
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(answer.screen.contains("^[[200~hi^[[201~^M"), "{answer:?}");
}

#[tokio::test]
async fn ask_notices_when_the_target_exits() {
    let (dir, mut c) = start_daemon().await;
    spawn_info(&mut c, "Once", &[], dir.path()).await;
    c.wait_for("Once", "$").await;
    let answer: Answer = serde_json::from_value(
        c.call(ask_call("Once", "exit", 2_000, Some(10_000)))
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(answer.exited, "{answer:?}");
}

#[tokio::test]
async fn a_terminal_cannot_ask_itself() {
    let (dir, mut c) = start_daemon().await;
    let me = spawn_info(&mut c, "Me", &["sleep", "30"], dir.path()).await;
    let refused = c
        .call_as(Some(&me.id), ask_call("Me", "hi", 300, Some(1_000)))
        .await
        .unwrap_err();
    assert!(refused.contains("cannot ask itself"), "{refused}");
}

fn create_role(name: &str, prompt: &str) -> Call {
    Call::RoleCreate(RoleParams {
        name: name.into(),
        prompt: prompt.into(),
    })
}

fn spawn_with_role(name: &str, cmd: &[&str], cwd: &std::path::Path, role: &str) -> Call {
    Call::Spawn(SpawnParams {
        name: name.into(),
        command: cmd.iter().map(|s| s.to_string()).collect(),
        cwd: Some(cwd.to_path_buf()),
        size: None,
        role: Some(role.into()),
    })
}

fn assign(target: &str, role: Option<&str>) -> Call {
    Call::RoleAssign(RoleAssignParams {
        target: target.into(),
        role: role.map(str::to_owned),
    })
}

#[tokio::test]
async fn generic_agents_start_in_a_role_directory() {
    let (dir, mut c) = start_daemon().await;
    c.call(create_role("Reviewer", "review every diff"))
        .await
        .unwrap();
    let script = r#"pwd; head -1 AGENTS.md; grep -c "review every diff" CLAUDE.md GEMINI.md; echo "role=$FUGUE_ROLE"; sleep 30"#;
    let info: TerminalInfo = serde_json::from_value(
        c.call(spawn_with_role(
            "Rev",
            &["sh", "-c", script],
            dir.path(),
            "reviewer",
        ))
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(info.role.as_deref(), Some("Reviewer"));
    assert_eq!(
        info.cwd,
        dir.path(),
        "the terminal still reports the project directory"
    );
    let screen = c.wait_for("Rev", "role=Reviewer").await;
    assert!(screen.contains("role-runs"), "{screen}");
    assert!(screen.contains("# Your role: Reviewer"), "{screen}");
    assert!(
        screen.contains("CLAUDE.md:1") && screen.contains("GEMINI.md:1"),
        "{screen}"
    );
}

#[tokio::test]
async fn flag_capable_agents_get_the_role_and_stay_in_the_project() {
    let (dir, mut c) = start_daemon().await;
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let fake = bin.join("claude");
    std::fs::write(
        &fake,
        "#!/bin/sh\necho \"args: $*\"\necho \"here: $(pwd)\"\nsleep 30\n",
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();

    c.call(create_role("Reviewer", "review every diff"))
        .await
        .unwrap();
    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).unwrap();
    c.call(spawn_with_role(
        "Claude",
        &[fake.to_str().unwrap(), "--model", "sonnet"],
        &project,
        "Reviewer",
    ))
    .await
    .unwrap();
    let screen = c.wait_for("Claude", "here:").await;
    assert!(
        screen.contains("--model sonnet --append-system-prompt-file"),
        "{screen}"
    );
    assert!(
        screen.contains(&format!("here: {}", project.display())),
        "{screen}"
    );
}

#[tokio::test]
async fn assigning_a_role_restarts_the_agent_and_tells_watchers() {
    let (dir, mut c) = start_daemon().await;
    c.call(create_role("Reviewer", "review every diff"))
        .await
        .unwrap();
    let script = r#"echo "role=${FUGUE_ROLE:-none}"; sleep 30"#;
    let before = spawn_info(&mut c, "Worker", &["sh", "-c", script], dir.path()).await;
    c.wait_for("Worker", "role=none").await;
    c.call(Call::Attach(Target {
        target: "Worker".into(),
    }))
    .await
    .unwrap();

    let after: TerminalInfo =
        serde_json::from_value(c.call(assign("Worker", Some("Reviewer"))).await.unwrap()).unwrap();
    assert_eq!(after.id, before.id, "the terminal keeps its identity");
    assert_eq!(after.role.as_deref(), Some("Reviewer"));
    loop {
        if matches!(c.next_event().await.kind, EventKind::Replaced) {
            break;
        }
    }
    let again: Attached = serde_json::from_value(
        c.call(Call::Attach(Target {
            target: "Worker".into(),
        }))
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        again.info.role.as_deref(),
        Some("Reviewer"),
        "re-attaching right after `replaced` reaches the new process"
    );
    c.wait_for("Worker", "role=Reviewer").await;

    let cleared: TerminalInfo =
        serde_json::from_value(c.call(assign("Worker", None)).await.unwrap()).unwrap();
    assert_eq!(cleared.role, None);
    c.wait_for("Worker", "role=none").await;
}

#[tokio::test]
async fn role_rules_for_agents_and_deletion() {
    let (dir, mut c) = start_daemon().await;
    let agent = spawn_info(&mut c, "Agent", &["sleep", "30"], dir.path()).await;
    c.call(create_role("Reviewer", "review every diff"))
        .await
        .unwrap();

    let roles: Vec<RoleInfo> =
        serde_json::from_value(c.call_as(Some(&agent.id), Call::Roles).await.unwrap()).unwrap();
    assert_eq!(roles.len(), 1, "anyone can list roles");
    c.call_as(
        Some(&agent.id),
        Call::RoleShow(RoleName {
            name: "reviewer".into(),
        }),
    )
    .await
    .unwrap();
    let refused = c
        .call_as(Some(&agent.id), create_role("Other", "x"))
        .await
        .unwrap_err();
    assert!(refused.contains("not the conductor"), "{refused}");

    let missing = c
        .call(spawn_with_role("X", &["sleep", "30"], dir.path(), "Nope"))
        .await
        .unwrap_err();
    assert!(missing.contains("no role named `Nope`"), "{missing}");

    c.call(spawn_with_role(
        "User",
        &["sh", "-c", "sleep 30"],
        dir.path(),
        "Reviewer",
    ))
    .await
    .unwrap();
    let delete = |force| {
        Call::RoleDelete(RoleDeleteParams {
            name: "Reviewer".into(),
            force,
        })
    };
    let in_use = c.call(delete(false)).await.unwrap_err();
    assert!(in_use.contains("used by User"), "{in_use}");
    c.call(delete(true)).await.unwrap();
    let list: Vec<TerminalInfo> =
        serde_json::from_value(c.call(Call::List).await.unwrap()).unwrap();
    assert!(list.iter().all(|t| t.role.is_none()), "{list:?}");
    let runs = std::fs::read_dir(dir.path().join("data/role-runs"))
        .unwrap()
        .count();
    assert_eq!(runs, 0, "forced deletion removes the run directories");
}

#[tokio::test]
async fn a_shell_remains_when_the_agent_exits() {
    let (dir, mut c) = start_daemon().await;
    spawn_info(
        &mut c,
        "Agent",
        &["sh", "-c", "echo agent-done"],
        dir.path(),
    )
    .await;
    c.wait_for("Agent", "agent-done").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    c.call(Call::Send(SendParams {
        target: "Agent".into(),
        data: b"echo still-$((40 + 2))\r".to_vec(),
    }))
    .await
    .unwrap();
    c.wait_for("Agent", "still-42").await;
    let list: Vec<TerminalInfo> =
        serde_json::from_value(c.call(Call::List).await.unwrap()).unwrap();
    assert_eq!(list[0].status, TerminalStatus::Running);
}

#[tokio::test]
async fn killing_a_terminal_also_stops_its_agent() {
    let (dir, mut c) = start_daemon().await;
    let marker = format!("{}", 30_000 + std::process::id() % 9_000);
    spawn_info(&mut c, "Sleeper", &["sleep", &marker], dir.path()).await;
    let running = || {
        std::process::Command::new("pgrep")
            .args(["-f", &format!("^sleep {marker}$")])
            .status()
            .unwrap()
            .success()
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    while !running() {
        assert!(Instant::now() < deadline, "the agent never started");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    c.call(Call::Kill(Target {
        target: "Sleeper".into(),
    }))
    .await
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while running() {
        assert!(Instant::now() < deadline, "the agent outlived its terminal");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn start_persistent(dir: &tempfile::TempDir, tag: &str) -> (Arc<Daemon>, Conn) {
    let sock = dir.path().join(format!("{tag}.sock"));
    let config = DaemonConfig {
        socket_path: sock.clone(),
        cli_dir: None,
        shell: "/bin/sh".into(),
    };
    let store = Store::open(&dir.path().join("state.db")).unwrap();
    let roles = RoleBook::open(&dir.path().join("data")).unwrap();
    let notes = NoteBook::open(&dir.path().join("data")).unwrap();
    let daemon = Arc::new(Daemon::new(config, store, roles, notes));
    daemon.restore();
    let listener = server::bind(&sock).await.unwrap();
    tokio::spawn(server::serve(listener, Arc::clone(&daemon)));
    let (r, w) = UnixStream::connect(&sock).await.unwrap().into_split();
    let conn = Conn {
        r: BufReader::new(r),
        w,
        id: 0,
        events: VecDeque::new(),
    };
    (daemon, conn)
}

#[tokio::test]
async fn a_restarted_daemon_brings_its_terminals_back() {
    let dir = tempfile::tempdir().unwrap();
    let (first, mut c) = start_persistent(&dir, "first").await;
    c.call(create_role("Reviewer", "review every diff"))
        .await
        .unwrap();
    let lead = spawn_info(&mut c, "Lead", &["sleep", "300"], dir.path()).await;
    let script = r#"echo "role=$FUGUE_ROLE"; sleep 300"#;
    let rev: TerminalInfo = serde_json::from_value(
        c.call(spawn_with_role(
            "Rev",
            &["sh", "-c", script],
            dir.path(),
            "Reviewer",
        ))
        .await
        .unwrap(),
    )
    .unwrap();
    spawn_info(&mut c, "Gone", &["sleep", "300"], dir.path()).await;
    c.call(Call::Kill(Target {
        target: "Gone".into(),
    }))
    .await
    .unwrap();
    c.call(Call::Connect(Link {
        a: "Lead".into(),
        b: "Rev".into(),
    }))
    .await
    .unwrap();
    c.call(conductor("Lead", true)).await.unwrap();
    first.shutdown();

    let (_second, mut c) = start_persistent(&dir, "second").await;
    let list: Vec<TerminalInfo> =
        serde_json::from_value(c.call(Call::List).await.unwrap()).unwrap();
    let names: Vec<&str> = list.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["Lead", "Rev"], "removed terminals stay removed");
    assert_eq!(list[0].id, lead.id, "terminals keep their identity");
    assert!(list[0].is_conductor);
    assert_eq!(list[1].id, rev.id);
    assert_eq!(list[1].role.as_deref(), Some("Reviewer"));
    assert!(list.iter().all(|t| t.status == TerminalStatus::Running));

    let links: Vec<Connection> =
        serde_json::from_value(c.call(Call::Connections).await.unwrap()).unwrap();
    assert_eq!(links.len(), 1);
    c.wait_for("Rev", "role=Reviewer").await;
}

#[tokio::test]
async fn a_terminal_whose_directory_is_missing_waits_for_it_with_its_connections() {
    let dir = tempfile::tempdir().unwrap();
    let mount = dir.path().join("mnt");
    std::fs::create_dir_all(mount.join("project")).unwrap();
    let names = |v: Value| {
        let list: Vec<TerminalInfo> = serde_json::from_value(v).unwrap();
        list.into_iter().map(|t| t.name).collect::<Vec<_>>()
    };

    let (first, mut c) = start_persistent(&dir, "first").await;
    spawn_info(&mut c, "Lead", &["sleep", "300"], dir.path()).await;
    spawn_info(&mut c, "Away", &["sleep", "300"], &mount.join("project")).await;
    c.call(Call::Connect(Link {
        a: "Lead".into(),
        b: "Away".into(),
    }))
    .await
    .unwrap();
    first.shutdown();

    std::fs::rename(&mount, dir.path().join("unmounted")).unwrap();
    let (second, mut c) = start_persistent(&dir, "second").await;
    assert_eq!(names(c.call(Call::List).await.unwrap()), ["Lead"]);
    second.shutdown();

    std::fs::rename(dir.path().join("unmounted"), &mount).unwrap();
    let (_third, mut c) = start_persistent(&dir, "third").await;
    assert_eq!(names(c.call(Call::List).await.unwrap()), ["Lead", "Away"]);
    let links: Vec<Connection> =
        serde_json::from_value(c.call(Call::Connections).await.unwrap()).unwrap();
    assert_eq!(links.len(), 1, "the connection waited too");
}

struct Fugued(std::process::Child);

impl Fugued {
    fn start(dir: &std::path::Path, sock: &str) -> Self {
        let data = dir.join("data");
        let child = std::process::Command::new(env!("CARGO_BIN_EXE_fugued"))
            .current_dir(dir)
            .arg("--data-dir")
            .arg(&data)
            .arg("--socket")
            .arg(sock)
            .env("SHELL", "/bin/sh")
            .env("HOME", &data)
            .env("FUGUE_LOG", "warn")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        Self(child)
    }

    async fn wait_for_exit(&mut self) -> Option<(std::process::ExitStatus, String)> {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Some(status) = self.0.try_wait().unwrap() {
                let mut stderr = String::new();
                std::io::Read::read_to_string(&mut self.0.stderr.take().unwrap(), &mut stderr)
                    .unwrap();
                return Some((status, stderr));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        None
    }
}

impl Drop for Fugued {
    fn drop(&mut self) {
        if let Ok(None) = self.0.try_wait() {
            // safety: the child is not reaped yet, so its pid still names it
            unsafe { libc::kill(self.0.id() as i32, libc::SIGTERM) };
            let _ = self.0.wait();
        }
    }
}

async fn connect(sock: &std::path::Path) -> Conn {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(stream) = UnixStream::connect(sock).await {
            let (r, w) = stream.into_split();
            return Conn {
                r: BufReader::new(r),
                w,
                id: 0,
                events: VecDeque::new(),
            };
        }
        assert!(Instant::now() < deadline, "no daemon at {}", sock.display());
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn a_second_daemon_on_the_same_data_refuses_before_restoring() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let starts = dir.path().join("starts");
    let _first = Fugued::start(dir.path(), "first.sock");
    let mut c = connect(&dir.path().join("first.sock")).await;
    let script = format!("echo start >> {}; sleep 300", starts.display());
    spawn_info(&mut c, "Agent", &["sh", "-c", &script], dir.path()).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while !starts.exists() {
        assert!(Instant::now() < deadline, "the agent never started");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let mut second = Fugued::start(dir.path(), "second.sock");
    let exit = second.wait_for_exit().await;
    let started = std::fs::read_to_string(&starts).unwrap();
    let (status, stderr) =
        exit.unwrap_or_else(|| panic!("the second daemon kept running; agent starts:\n{started}"));
    assert!(!status.success());
    assert!(
        stderr.contains("already using") && stderr.contains(&*data.to_string_lossy()),
        "{stderr}"
    );
    assert_eq!(started, "start\n", "the saved agent was launched again");
    let list: Vec<TerminalInfo> =
        serde_json::from_value(c.call(Call::List).await.unwrap()).unwrap();
    assert_eq!(list[0].status, TerminalStatus::Running);
}

#[tokio::test]
async fn a_daemon_that_cannot_bind_restores_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let sock = dir.path().join("fugue.sock");
    let rev: TerminalInfo = {
        let _daemon = Fugued::start(dir.path(), "fugue.sock");
        let mut c = connect(&sock).await;
        c.call(create_role("Reviewer", "review every diff"))
            .await
            .unwrap();
        serde_json::from_value(
            c.call(spawn_with_role(
                "Rev",
                &["sleep", "300"],
                dir.path(),
                "Reviewer",
            ))
            .await
            .unwrap(),
        )
        .unwrap()
    };
    let kept = data.join("role-runs").join(&rev.id).join("kept");
    std::fs::write(&kept, "").unwrap();

    let _occupant = server::bind(&sock).await.unwrap();
    let mut refused = Fugued::start(dir.path(), "fugue.sock");
    let (status, stderr) = refused
        .wait_for_exit()
        .await
        .expect("a daemon without its socket exits");
    assert!(!status.success());
    assert!(stderr.contains("already listening"), "{stderr}");
    assert!(kept.exists(), "the saved agent was prepared for a relaunch");
}

#[tokio::test]
async fn a_bare_socket_name_is_relative_to_the_working_directory() {
    let dir = tempfile::tempdir().unwrap();
    let _daemon = Fugued::start(dir.path(), "fugue.sock");
    let mut c = connect(&dir.path().join("fugue.sock")).await;
    c.call(Call::Hello).await.unwrap();
}

#[tokio::test]
async fn agents_reach_connected_and_chained_notes_and_respect_locks() {
    let (dir, mut c) = start_daemon().await;
    let a = spawn_info(&mut c, "Bach", &["sleep", "300"], dir.path()).await;
    let b = spawn_info(&mut c, "Ravel", &["sleep", "300"], dir.path()).await;

    let n1: NoteInfo = serde_json::from_value(
        c.call_as(
            Some(&a.id),
            Call::NoteCreate(NoteCreateParams {
                content: "# Brief\ntodo\ntodo".into(),
                name: None,
                color: Some("blue".into()),
                stack: None,
            }),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(n1.name, "brief");
    assert_eq!(n1.updated_by.as_deref(), Some("Bach"));

    let n2: NoteInfo = serde_json::from_value(
        c.call(Call::NoteCreate(NoteCreateParams {
            content: "chained detail".into(),
            name: Some("details".into()),
            color: None,
            stack: None,
        }))
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(n2.updated_by.as_deref(), Some("person"));

    c.call(Call::Connect(Link {
        a: n1.name.clone(),
        b: n2.name.clone(),
    }))
    .await
    .unwrap();

    let peers_a: Peers =
        serde_json::from_value(c.call_as(Some(&a.id), Call::Peers).await.unwrap()).unwrap();
    let names_a: Vec<&str> = peers_a.notes.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(names_a, ["brief", "details"]);

    let denied = c
        .call_as(
            Some(&b.id),
            Call::NoteRead(NoteReadParams {
                name: "brief".into(),
                offset: None,
                limit: None,
            }),
        )
        .await
        .unwrap_err();
    assert!(denied.contains("no connection to note"), "{denied}");

    let ambiguous = c
        .call_as(
            Some(&a.id),
            Call::NoteEdit(NoteEditParams {
                name: "brief".into(),
                old: "todo".into(),
                new: "done".into(),
                all: false,
            }),
        )
        .await
        .unwrap_err();
    assert!(ambiguous.contains("2 times"), "{ambiguous}");

    c.call_as(
        Some(&a.id),
        Call::NoteEdit(NoteEditParams {
            name: "brief".into(),
            old: "todo".into(),
            new: "done".into(),
            all: true,
        }),
    )
    .await
    .unwrap();

    let text: NoteText = serde_json::from_value(
        c.call_as(
            Some(&a.id),
            Call::NoteRead(NoteReadParams {
                name: "brief".into(),
                offset: Some(2),
                limit: Some(2),
            }),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(text.numbered, "[lines 2-3 of 3]\n2\tdone\n3\tdone");

    c.call(Call::NoteStyle(NoteStyleParams {
        name: "brief".into(),
        rename: None,
        color: None,
        locked: Some(true),
    }))
    .await
    .unwrap();

    let locked_err = c
        .call_as(
            Some(&a.id),
            Call::NoteWrite(NoteWriteParams {
                name: "brief".into(),
                content: "overwrite".into(),
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(locked_err, "note is locked");

    let delete_err = c
        .call_as(
            Some(&a.id),
            Call::NoteDelete(NoteDeleteParams {
                name: Some("brief".into()),
                stack: None,
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(delete_err, "note is locked");

    let unlock_err = c
        .call_as(
            Some(&a.id),
            Call::NoteStyle(NoteStyleParams {
                name: "brief".into(),
                rename: None,
                color: None,
                locked: Some(false),
            }),
        )
        .await
        .unwrap_err();
    assert!(unlock_err.contains("only a person"), "{unlock_err}");
}

#[tokio::test]
async fn agents_only_file_notes_into_stacks_they_reach_or_create() {
    let (dir, mut c) = start_daemon().await;
    let agent = spawn_info(&mut c, "Bach", &["sleep", "300"], dir.path()).await;
    let create = |name: &str, stack: Option<&str>| {
        Call::NoteCreate(NoteCreateParams {
            content: "text".into(),
            name: Some(name.into()),
            color: None,
            stack: stack.map(Into::into),
        })
    };
    let stack = |name: &str, stack: Option<&str>| {
        Call::NoteStack(NoteStackParams {
            name: name.into(),
            stack: stack.map(Into::into),
        })
    };
    c.call(create("secret", Some("private"))).await.unwrap();
    c.call_as(Some(&agent.id), create("mine", None))
        .await
        .unwrap();
    c.call_as(Some(&agent.id), create("private", None))
        .await
        .unwrap();

    for denied in [
        create("sneak", Some("private")),
        stack("mine", Some("private")),
        stack("private", None),
    ] {
        let err = c.call_as(Some(&agent.id), denied).await.unwrap_err();
        assert_eq!(err, "no connection to stack `private`; connect to it first");
    }

    c.call_as(Some(&agent.id), stack("mine", Some("own")))
        .await
        .unwrap();
    c.call_as(Some(&agent.id), create("more", Some("own")))
        .await
        .unwrap();
    let peers: Peers =
        serde_json::from_value(c.call_as(Some(&agent.id), Call::Peers).await.unwrap()).unwrap();
    let names: Vec<&str> = peers.notes.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(names, ["mine", "more", "private"]);

    c.call(create("filed-by-person", Some("private")))
        .await
        .unwrap();
}

#[tokio::test]
async fn stacking_rewires_connections_and_survives_restart() {
    let dir = tempfile::tempdir().unwrap();
    let (first, mut c) = start_persistent(&dir, "first").await;
    let lead = spawn_info(&mut c, "Lead", &["sleep", "300"], dir.path()).await;

    let n1: NoteInfo = serde_json::from_value(
        c.call_as(
            Some(&lead.id),
            Call::NoteCreate(NoteCreateParams {
                content: "first card".into(),
                name: Some("card-1".into()),
                color: None,
                stack: None,
            }),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    let _n2: NoteInfo = serde_json::from_value(
        c.call(Call::NoteCreate(NoteCreateParams {
            content: "second card".into(),
            name: Some("card-2".into()),
            color: Some("green".into()),
            stack: Some("sprint".into()),
        }))
        .await
        .unwrap(),
    )
    .unwrap();

    let stacked: NoteInfo = serde_json::from_value(
        c.call(Call::NoteStack(NoteStackParams {
            name: n1.name.clone(),
            stack: Some("sprint".into()),
        }))
        .await
        .unwrap(),
    )
    .unwrap();
    let stack_id = stacked.stack_id.clone().expect("note is in a stack");

    let peers: Peers =
        serde_json::from_value(c.call_as(Some(&lead.id), Call::Peers).await.unwrap()).unwrap();
    let note_names: Vec<&str> = peers.notes.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(note_names, ["card-1", "card-2"]);
    assert_eq!(peers.stacks.len(), 1);
    assert_eq!(peers.stacks[0].id, stack_id);

    first.shutdown();

    let (_second, mut c) = start_persistent(&dir, "second").await;
    let peers: Peers =
        serde_json::from_value(c.call_as(Some(&lead.id), Call::Peers).await.unwrap()).unwrap();
    let note_names: Vec<&str> = peers.notes.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(note_names, ["card-1", "card-2"]);

    let freed: NoteInfo = serde_json::from_value(
        c.call(Call::NoteUnstack(NoteName {
            name: "card-1".into(),
        }))
        .await
        .unwrap(),
    )
    .unwrap();
    assert!(freed.stack_id.is_none());

    let deleted: Vec<String> = serde_json::from_value(
        c.call(Call::NoteDelete(NoteDeleteParams {
            name: None,
            stack: Some("sprint".into()),
        }))
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(deleted, ["card-2"]);

    let stacks: Vec<StackInfo> =
        serde_json::from_value(c.call(Call::Stacks).await.unwrap()).unwrap();
    assert!(stacks.is_empty());
}

#[tokio::test]
async fn importing_links_or_copies_files_over_the_socket() {
    let (dir, mut c) = start_daemon().await;
    let lead = spawn_info(&mut c, "Lead", &["sleep", "300"], dir.path()).await;
    let file = dir.path().join("plan.md");
    std::fs::write(&file, "# Plan\nstep 1\n").unwrap();

    let linked: NoteInfo = serde_json::from_value(
        c.call_as(
            Some(&lead.id),
            Call::NoteImport(NoteImportParams {
                path: file.clone(),
                copy: false,
                name: None,
                color: None,
                stack: None,
            }),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(linked.name, "plan");
    assert!(linked.linked_file.is_some());

    c.call_as(
        Some(&lead.id),
        Call::NoteEdit(NoteEditParams {
            name: "plan".into(),
            old: "step 1".into(),
            new: "step one".into(),
            all: false,
        }),
    )
    .await
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "# Plan\nstep one\n"
    );

    c.call_as(
        Some(&lead.id),
        Call::NoteDelete(NoteDeleteParams {
            name: Some("plan".into()),
            stack: None,
        }),
    )
    .await
    .unwrap();
    assert!(file.exists(), "linked file survives note deletion");
}
