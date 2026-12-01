use std::io::{Read, Write};
use std::num::NonZeroU16;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;

use anyhow::{Context, Result};
use fugue_protocol::{Screen, TermSize, TerminalInfo, TerminalStatus};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

const SCROLLBACK: usize = 5_000;

fn to_nonzero(n: u16) -> NonZeroU16 {
    NonZeroU16::new(n).unwrap_or(NonZeroU16::MIN)
}

pub struct SpawnSpec {
    pub id: String,
    pub name: String,
    pub command: Vec<String>,
    pub cwd: PathBuf,
    pub size: TermSize,
    pub env: Vec<(String, String)>,
}

pub struct Terminal {
    pub id: String,
    pub name: String,
    pub command: Vec<String>,
    pub cwd: PathBuf,
    parser: Arc<Mutex<vt100::Parser>>,
    writer: Mutex<Box<dyn Write + Send>>,
    master: Mutex<Box<dyn MasterPty + Send>>,
    child: Mutex<Box<dyn Child + Send + Sync>>,
    status: Arc<Mutex<TerminalStatus>>,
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

        let mut cmd = match spec.command.split_first() {
            Some((program, args)) => {
                let mut cmd = CommandBuilder::new(program);
                cmd.args(args);
                cmd
            }
            None => CommandBuilder::new_default_prog(),
        };
        cmd.cwd(&spec.cwd);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        for (k, v) in &spec.env {
            cmd.env(k, v);
        }

        let child = pty
            .slave
            .spawn_command(cmd)
            .with_context(|| format!("spawning {:?}", spec.command))?;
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
            parser: Arc::new(Mutex::new(vt100::Parser::new(
                to_nonzero(spec.size.rows),
                to_nonzero(spec.size.cols),
                SCROLLBACK,
            ))),
            writer: Mutex::new(writer),
            master: Mutex::new(pty.master),
            child: Mutex::new(child),
            status: Arc::new(Mutex::new(TerminalStatus::Running)),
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
                        Ok(n) => term.parser.lock().unwrap().process(&buf[..n]),
                    }
                }
                let code = term
                    .child
                    .lock()
                    .unwrap()
                    .wait()
                    .ok()
                    .map(|s| s.exit_code());
                *term.status.lock().unwrap() = TerminalStatus::Exited { code };
                tracing::info!(id = %term.id, name = %term.name, ?code, "terminal exited");
            })
            .expect("spawning pty reader thread");
    }

    pub fn info(&self) -> TerminalInfo {
        TerminalInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            command: self.command.clone(),
            cwd: self.cwd.clone(),
            status: self.status.lock().unwrap().clone(),
        }
    }

    pub fn write(&self, data: &[u8]) -> Result<()> {
        let mut w = self.writer.lock().unwrap();
        w.write_all(data)?;
        w.flush()?;
        Ok(())
    }

    pub fn screen(&self, last_lines: Option<usize>) -> Screen {
        let parser = self.parser.lock().unwrap();
        let screen = parser.screen();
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

    pub fn resize(&self, size: TermSize) -> Result<()> {
        self.master.lock().unwrap().resize(PtySize {
            rows: size.rows,
            cols: size.cols,
            pixel_width: 0,
            pixel_height: 0,
        })?;
        self.parser
            .lock()
            .unwrap()
            .set_size(to_nonzero(size.rows), to_nonzero(size.cols));
        Ok(())
    }

    pub fn kill(&self) -> Result<()> {
        if matches!(*self.status.lock().unwrap(), TerminalStatus::Running) {
            self.child.lock().unwrap().kill()?;
        }
        Ok(())
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.kill();
    }
}
