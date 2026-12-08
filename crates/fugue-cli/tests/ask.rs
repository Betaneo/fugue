use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::process::Command;

use fugue_protocol::{Answer, Outcome, Request, Response};

fn answer_one_ask_with(listener: UnixListener, answer: Answer) {
    let (stream, _) = listener.accept().unwrap();
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line).unwrap();
    let request: Request = serde_json::from_str(&line).unwrap();
    let response = Response {
        id: request.id,
        outcome: Outcome::Result(serde_json::to_value(answer).unwrap()),
    };
    writeln!(&stream, "{}", serde_json::to_string(&response).unwrap()).unwrap();
}

#[test]
fn ask_exits_3_when_the_target_exits_while_answering() {
    let dir = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(dir.path().join("s.sock")).unwrap();
    let daemon = std::thread::spawn(move || {
        answer_one_ask_with(
            listener,
            Answer {
                name: "Once".into(),
                answer: "bye".into(),
                screen: "$ exit\nbye".into(),
                elapsed_ms: 5,
                timed_out: false,
                exited: true,
            },
        )
    });

    let out = Command::new(env!("CARGO_BIN_EXE_fugue"))
        .current_dir(dir.path())
        .args(["--socket", "s.sock", "ask", "Once", "exit"])
        .env_remove(fugue_protocol::ENV_TERMINAL_ID)
        .output()
        .unwrap();
    daemon.join().unwrap();

    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(3), "{stderr}");
    assert!(stderr.contains("exited while answering"), "{stderr}");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "bye\n");
}
