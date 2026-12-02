use std::io::{Read, Write};
use std::num::NonZeroU16;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Instant;

use anyhow::{Context, Result};
use fugue_protocol::{Screen, TermSize, TerminalInfo, TerminalStatus};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use tokio::sync::broadcast;

const SCROLLBACK: usize = 5_000;
const INHERITED_EXACT: &[&str] = &[
    "CLAUDECODE",
    "CLAUDE_PID",
    "CLAUDE_EFFORT",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_CODE_SSE_PORT",
    "INIT_CWD",
    "TERM_PROGRAM",
    "TERM_PROGRAM_VERSION",
];
const INHERITED_PREFIXES: &[&str] = &[
    "CLAUDE_CODE_CHILD_",
    "CLAUDE_CODE_SESSION_",
    "CLAUDE_CODE_MESSAGING_",
    "MAESTRI_",
    "FUGUE_",
    "npm_",
];

// the daemon may be started from inside another agent or tool; its session markers and tokens must not reach new terminals
pub fn is_inherited_session_var(key: &str) -> bool {
    INHERITED_EXACT.contains(&key) || INHERITED_PREFIXES.iter().any(|p| key.starts_with(p))
}
const EVENT_BUFFER: usize = 1_024;

fn to_nonzero(n: u16) -> NonZeroU16 {
    NonZeroU16::new(n).unwrap_or(NonZeroU16::MIN)
}

pub struct SpawnSpec {
    pub id: String,
    pub name: String,
    pub command: Vec<String>,
    pub cwd: PathBuf,
    pub program: Vec<String>,
    pub workdir: PathBuf,
    pub role: Option<String>,
    pub size: TermSize,
    pub env: Vec<(String, String)>,
}

#[derive(Debug, Clone)]
pub enum TermEvent {
    Output(Arc<[u8]>),
    Exited(Option<u32>),
    Replaced,
}

#[derive(Debug, Clone, Copy)]
pub struct Activity {
    pub output_seq: u64,
    pub last_output: Instant,
    pub is_running: bool,
    pub wants_bracketed_paste: bool,
}

pub struct Snapshot {
    pub info: TerminalInfo,
    pub size: TermSize,
    pub screen: Vec<u8>,
}

#[derive(Default)]
struct DroppedRows(u64);

impl vt100::Callbacks for DroppedRows {
    fn on_scroll(&mut self, _: vt100::capture::RowContents<'_>, alternate_screen: bool) {
        if !alternate_screen {
            self.0 += 1;
        }
    }
}

struct State {
    parser: vt100::Parser<DroppedRows>,
    status: TerminalStatus,
    output_seq: u64,
    last_output: Instant,
}

pub struct Terminal {
    pub id: String,
    pub name: String,
    pub command: Vec<String>,
    pub cwd: PathBuf,
    role: Mutex<Option<String>>,
    is_conductor: AtomicBool,
    ask_lock: tokio::sync::Mutex<()>,
    state: Mutex<State>,
    events: broadcast::Sender<TermEvent>,
    writer: Mutex<Box<dyn Write + Send>>,
    master: Mutex<Box<dyn MasterPty + Send>>,
    child: Mutex<Box<dyn Child + Send + Sync>>,
}

impl Terminal {
    pub fn spawn(spec: SpawnSpec) -> Result<Arc<Self>> {
        let pty = native_pty_system()
            .openpty(PtySize {
                rows: spec.size.rows,
                cols: spec.size.cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("opening pty")?;

        let mut cmd = match spec.program.split_first() {
            Some((program, args)) => {
                let mut cmd = CommandBuilder::new(program);
                cmd.args(args);
                cmd
            }
            None => CommandBuilder::new_default_prog(),
        };
        cmd.cwd(&spec.workdir);
        for (key, _) in std::env::vars_os() {
            if key.to_str().is_some_and(is_inherited_session_var) {
                cmd.env_remove(&key);
            }
        }
        cmd.env("TERM_PROGRAM", "fugue");
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        for (k, v) in &spec.env {
            cmd.env(k, v);
        }

        let child = pty
            .slave
            .spawn_command(cmd)
            .with_context(|| format!("spawning {:?}", spec.program))?;
        // the child owns the slave end; keeping it open here would hide eof from the reader
        drop(pty.slave);

        let reader = pty
            .master
            .try_clone_reader()
            .context("cloning pty reader")?;
        let writer = pty.master.take_writer().context("taking pty writer")?;

        let term = Arc::new(Self {
            id: spec.id,
            name: spec.name,
            command: spec.command,
            cwd: spec.cwd,
            role: Mutex::new(spec.role),
            is_conductor: AtomicBool::new(false),
            ask_lock: tokio::sync::Mutex::new(()),
            state: Mutex::new(State {
                parser: vt100::Parser::new_with_callbacks(
                    to_nonzero(spec.size.rows),
                    to_nonzero(spec.size.cols),
                    SCROLLBACK,
                    DroppedRows::default(),
                ),
                status: TerminalStatus::Running,
                output_seq: 0,
                last_output: Instant::now(),
            }),
            events: broadcast::channel(EVENT_BUFFER).0,
            writer: Mutex::new(writer),
            master: Mutex::new(pty.master),
            child: Mutex::new(child),
        });
        term.start_reader(reader);
        Ok(term)
    }

    fn start_reader(self: &Arc<Self>, mut reader: Box<dyn Read + Send>) {
        let term = Arc::clone(self);
        thread::Builder::new()
            .name(format!("pty-{}", &self.id[..8.min(self.id.len())]))
            .spawn(move || {
                let mut buf = [0u8; 8192];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => term.apply_output(&buf[..n]),
                    }
                }
                let code = term
                    .child
                    .lock()
                    .unwrap()
                    .wait()
                    .ok()
                    .map(|s| s.exit_code());
                term.mark_exited(code);
            })
            .expect("spawning pty reader thread");
    }

    // processing and broadcasting under the state lock keeps `subscribe` gap-free
    fn apply_output(&self, bytes: &[u8]) {
        let mut state = self.state.lock().unwrap();
        state.parser.process(bytes);
        state.output_seq += 1;
        state.last_output = Instant::now();
        let _ = self.events.send(TermEvent::Output(bytes.into()));
    }

    fn mark_exited(&self, code: Option<u32>) {
        let mut state = self.state.lock().unwrap();
        state.status = TerminalStatus::Exited { code };
        let _ = self.events.send(TermEvent::Exited(code));
        tracing::info!(id = %self.id, name = %self.name, ?code, "terminal exited");
    }

    pub fn subscribe(&self) -> (Snapshot, broadcast::Receiver<TermEvent>) {
        let state = self.state.lock().unwrap();
        let receiver = self.events.subscribe();
        let screen = state.parser.screen();
        let (rows, cols) = screen.size();
        let snapshot = Snapshot {
            info: self.info_with(&state.status),
            size: TermSize {
                rows: rows.get(),
                cols: cols.get(),
            },
            screen: screen.state_formatted().into_bytes(),
        };
        (snapshot, receiver)
    }

    fn info_with(&self, status: &TerminalStatus) -> TerminalInfo {
        TerminalInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            command: self.command.clone(),
            cwd: self.cwd.clone(),
            status: status.clone(),
            is_conductor: self.is_conductor(),
            role: self.role(),
        }
    }

    pub fn is_conductor(&self) -> bool {
        self.is_conductor.load(Ordering::Relaxed)
    }

    pub fn set_conductor(&self, enabled: bool) {
        self.is_conductor.store(enabled, Ordering::Relaxed);
    }

    pub fn ask_lock(&self) -> &tokio::sync::Mutex<()> {
        &self.ask_lock
    }

    pub fn activity(&self) -> Activity {
        let state = self.state.lock().unwrap();
        Activity {
            output_seq: state.output_seq,
            last_output: state.last_output,
            is_running: matches!(state.status, TerminalStatus::Running),
            wants_bracketed_paste: state.parser.screen().bracketed_paste(),
        }
    }

    pub fn info(&self) -> TerminalInfo {
        self.info_with(&self.state.lock().unwrap().status)
    }

    pub fn is_running(&self) -> bool {
        matches!(self.state.lock().unwrap().status, TerminalStatus::Running)
    }

    pub fn write(&self, data: &[u8]) -> Result<()> {
        let mut w = self.writer.lock().unwrap();
        w.write_all(data)?;
        w.flush()?;
        Ok(())
    }

    pub fn screen(&self, last_lines: Option<usize>) -> Screen {
        let state = self.state.lock().unwrap();
        let screen = state.parser.screen();
        let (rows, cols) = screen.size();
        let contents = screen.contents();
        let lines: Vec<&str> = contents.lines().map(str::trim_end).collect();
        let end = lines
            .iter()
            .rposition(|l| !l.is_empty())
            .map_or(0, |i| i + 1);
        let start = match last_lines {
            Some(n) => end.saturating_sub(n),
            None => 0,
        };
        Screen {
            rows: rows.get(),
            cols: cols.get(),
            text: lines[start..end].join("\n"),
        }
    }

    pub fn line_mark(&self) -> Option<u64> {
        first_visible_line(&self.state.lock().unwrap().parser)
    }

    pub fn text_since(&self, mark: Option<u64>) -> String {
        text_since(&mut self.state.lock().unwrap().parser, mark)
    }

    pub fn resize(&self, size: TermSize) -> Result<()> {
        self.master.lock().unwrap().resize(PtySize {
            rows: size.rows,
            cols: size.cols,
            pixel_width: 0,
            pixel_height: 0,
        })?;
        self.state
            .lock()
            .unwrap()
            .parser
            .set_size(to_nonzero(size.rows), to_nonzero(size.cols));
        Ok(())
    }

    pub fn role(&self) -> Option<String> {
        self.role.lock().unwrap().clone()
    }

    pub fn clear_role(&self) {
        *self.role.lock().unwrap() = None;
    }

    pub fn size(&self) -> fugue_protocol::TermSize {
        let state = self.state.lock().unwrap();
        let (rows, cols) = state.parser.screen().size();
        fugue_protocol::TermSize {
            rows: rows.get(),
            cols: cols.get(),
        }
    }

    pub fn announce_replacement(&self) {
        let _ = self.events.send(TermEvent::Replaced);
    }

    pub fn kill(&self) -> Result<()> {
        if !self.is_running() {
            return Ok(());
        }
        if let Some(group) = self.master.lock().unwrap().process_group_leader()
            && group > 0
        {
            // safety: kill with a negative pid signals a process group and has no memory effects
            unsafe { libc::kill(-group, libc::SIGHUP) };
        }
        self.child.lock().unwrap().kill()?;
        Ok(())
    }
}

// lines are numbered from the first one the main screen ever showed, so a mark survives scrolling and the scrollback cap;
// on the alternate screen there is no mark, since the main screen's history has nothing to do with the program's answer
fn first_visible_line(parser: &vt100::Parser<DroppedRows>) -> Option<u64> {
    let screen = parser.screen();
    (!screen.alternate_screen()).then(|| parser.callbacks().0 + screen.scrollback_len() as u64)
}

fn text_since(parser: &mut vt100::Parser<DroppedRows>, mark: Option<u64>) -> String {
    let dropped = parser.callbacks().0;
    let screen = parser.screen_mut();
    let kept = screen.scrollback_len();
    let first = mark
        .and_then(|m| usize::try_from(m.saturating_sub(dropped)).ok())
        .map_or(kept, |n| n.min(kept));
    let page = usize::from(screen.size().0.get());
    let mut text = String::new();
    let mut offset = kept - first;
    while offset > 0 {
        screen.set_scrollback(offset);
        push_rows(screen, offset.min(page), &mut text);
        offset = offset.saturating_sub(page);
    }
    screen.set_scrollback(0);
    push_rows(screen, page, &mut text);
    text
}

fn push_rows(screen: &vt100::Screen, count: usize, text: &mut String) {
    for (i, row) in screen
        .rows(0, screen.size().1.get())
        .take(count)
        .enumerate()
    {
        text.push_str(&row);
        if !screen.row_wrapped(i as u16) {
            text.push('\n');
        }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.kill();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parser(rows: u16, scrollback: usize) -> vt100::Parser<DroppedRows> {
        vt100::Parser::new_with_callbacks(
            to_nonzero(rows),
            to_nonzero(10),
            scrollback,
            DroppedRows::default(),
        )
    }

    #[test]
    fn text_since_a_mark_keeps_rows_that_scrolled_off_and_joins_wrapped_ones() {
        let mut p = parser(3, 100);
        p.process(b"x\r\ny\r\nz\r\nold\r\n");
        let mark = first_visible_line(&p);
        p.process(b"0123456789abc\r\nb\r\nc");
        assert_eq!(text_since(&mut p, mark), "z\nold\n0123456789abc\nb\nc\n");
        assert_eq!(p.screen().contents(), "abc\nb\nc", "the view is left live");
    }

    #[test]
    fn text_since_a_mark_is_bounded_by_the_scrollback_cap_and_survives_it() {
        let mut p = parser(3, 2);
        p.process(b"1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7\r\n8");
        assert_eq!(text_since(&mut p, Some(0)), "4\n5\n6\n7\n8\n");
        let mark = first_visible_line(&p);
        p.process(b"\r\n9\r\n10");
        assert_eq!(text_since(&mut p, mark), "6\n7\n8\n9\n10\n");
    }

    #[test]
    fn text_since_a_mark_follows_resizes_and_stops_at_the_alternate_screen() {
        let mut p = parser(4, 100);
        p.process(b"old\r\n");
        let mark = first_visible_line(&p);
        p.process(b"a\r\nb\r\nc");
        p.set_size(to_nonzero(2), to_nonzero(10));
        p.process(b"\r\nd");
        assert_eq!(text_since(&mut p, mark), "old\na\nb\nc\nd\n");
        p.process(b"\x1b[?1049hfull");
        assert_eq!(text_since(&mut p, mark), "full\n\n");
    }

    #[test]
    fn a_mark_taken_on_the_alternate_screen_reads_only_the_visible_screen() {
        let mut p = parser(3, 100);
        p.process(b"old\r\nhistory\r\nlines\r\nmore\r\n\x1b[?1049hfull");
        let mark = first_visible_line(&p);
        p.process(b"\x1b[?1049lback\r\nanswer");
        assert_eq!(text_since(&mut p, mark), "more\nback\nanswer\n");
    }

    #[test]
    fn session_markers_and_tokens_are_not_inherited() {
        for key in [
            "CLAUDECODE",
            "CLAUDE_CODE_CHILD_SESSION",
            "CLAUDE_CODE_MESSAGING_TOKEN",
            "CLAUDE_CODE_SESSION_ID",
            "MAESTRI_SOCKET",
            "FUGUE_TERMINAL_ID",
            "npm_config_prefix",
            "TERM_PROGRAM",
        ] {
            assert!(is_inherited_session_var(key), "{key}");
        }
        for key in [
            "PATH",
            "HOME",
            "CLAUDE_CODE_USE_BEDROCK",
            "ANTHROPIC_API_KEY",
            "LANG",
        ] {
            assert!(!is_inherited_session_var(key), "{key}");
        }
    }
}
