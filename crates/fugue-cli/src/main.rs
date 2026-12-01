use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use fugue_protocol::{
    Call, CheckParams, Hello, Outcome, Request, Response, Screen, SendParams, SpawnParams, Target,
    TerminalInfo, TerminalStatus, decode_escapes,
};
use serde::de::DeserializeOwned;

#[derive(Parser)]
#[command(name = "fugue", version, about = "talk to the fugue daemon")]
struct Cli {
    #[arg(help = "daemon socket [default: $XDG_RUNTIME_DIR/fugue/fugue.sock]")]
    #[arg(long, env = fugue_protocol::ENV_SOCKET, global = true)]
    socket: Option<PathBuf>,

    #[arg(help = "print machine-readable JSON instead of text")]
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    #[command(about = "check that the daemon is reachable and speaks our protocol")]
    Ping,
    #[command(about = "list terminals")]
    List,
    #[command(about = "start a terminal running COMMAND (default: your login shell)")]
    Spawn {
        name: String,
        #[arg(long)]
        cwd: Option<PathBuf>,
        #[arg(last = true)]
        command: Vec<String>,
    },
    #[command(about = "print what a terminal is currently showing")]
    Check {
        target: String,
        #[arg(help = "only the last N non-blank lines")]
        #[arg(long, short = 'n')]
        lines: Option<usize>,
    },
    #[command(about = "type TEXT into a terminal, followed by Enter")]
    Send {
        target: String,
        text: String,
        #[arg(
            help = "send TEXT verbatim after decoding escapes (\\n \\r \\t \\e \\\\ \\xNN), no Enter added"
        )]
        #[arg(long)]
        raw: bool,
    },
    #[command(about = "kill a terminal")]
    Kill { target: String },
}

struct Client {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    next_id: u64,
}

impl Client {
    fn connect(path: &PathBuf) -> Result<Self> {
        let stream = UnixStream::connect(path).with_context(|| {
            format!(
                "cannot reach fugued at {} — is it running? (start it with `fugued`)",
                path.display()
            )
        })?;
        Ok(Self {
            reader: BufReader::new(stream.try_clone()?),
            writer: stream,
            next_id: 1,
        })
    }

    fn call<T: DeserializeOwned>(&mut self, call: Call) -> Result<T> {
        let id = self.next_id;
        self.next_id += 1;
        let mut line = serde_json::to_vec(&Request { id, call })?;
        line.push(b'\n');
        self.writer.write_all(&line)?;

        let mut buf = String::new();
        if self.reader.read_line(&mut buf)? == 0 {
            bail!("daemon closed the connection");
        }
        let resp: Response =
            serde_json::from_str(&buf).context("malformed response from daemon")?;
        if resp.id != id {
            bail!("response id {} does not match request id {id}", resp.id);
        }
        match resp.outcome {
            Outcome::Result(v) => Ok(serde_json::from_value(v)?),
            Outcome::Error(e) => bail!("{}", e.message),
        }
    }
}

fn print_json<T: serde::Serialize>(v: &T) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(v)?);
    Ok(())
}

fn run(cli: Cli) -> Result<()> {
    let socket = cli
        .socket
        .unwrap_or_else(fugue_protocol::default_socket_path);
    let mut client = Client::connect(&socket)?;

    match cli.cmd {
        Cmd::Ping => {
            let hello: Hello = client.call(Call::Hello)?;
            if hello.protocol_version != fugue_protocol::PROTOCOL_VERSION {
                bail!(
                    "daemon speaks protocol v{}, this CLI speaks v{}",
                    hello.protocol_version,
                    fugue_protocol::PROTOCOL_VERSION
                );
            }
            if cli.json {
                print_json(&hello)?;
            } else {
                println!(
                    "fugued {} (protocol v{})",
                    hello.daemon_version, hello.protocol_version
                );
            }
        }
        Cmd::List => {
            let terms: Vec<TerminalInfo> = client.call(Call::List)?;
            if cli.json {
                return print_json(&terms);
            }
            let me = std::env::var(fugue_protocol::ENV_TERMINAL_ID).ok();
            if terms.is_empty() {
                println!("(no terminals)");
            }
            for t in terms {
                let status = match t.status {
                    TerminalStatus::Running => "running".to_owned(),
                    TerminalStatus::Exited { code: Some(c) } => format!("exited {c}"),
                    TerminalStatus::Exited { code: None } => "exited".to_owned(),
                };
                let you = if me.as_deref() == Some(&t.id) {
                    "  (you)"
                } else {
                    ""
                };
                let cmd = if t.command.is_empty() {
                    "<shell>".to_owned()
                } else {
                    t.command.join(" ")
                };
                println!("{}{you}\n  {status} · {cmd} · {}", t.name, t.cwd.display());
            }
        }
        Cmd::Spawn { name, cwd, command } => {
            let cwd = match cwd {
                Some(c) => Some(std::path::absolute(c)?),
                None => Some(std::env::current_dir()?),
            };
            let info: TerminalInfo = client.call(Call::Spawn(SpawnParams {
                name,
                command,
                cwd,
                size: None,
            }))?;
            if cli.json {
                print_json(&info)?;
            } else {
                println!("{}", info.name);
            }
        }
        Cmd::Check { target, lines } => {
            let screen: Screen = client.call(Call::Check(CheckParams { target, lines }))?;
            if cli.json {
                print_json(&screen)?;
            } else {
                println!("{}", screen.text);
            }
        }
        Cmd::Send { target, text, raw } => {
            let data = if raw {
                decode_escapes(&text)?
            } else {
                let mut d = text.into_bytes();
                d.push(b'\r');
                d
            };
            let () = client.call(Call::Send(SendParams { target, data }))?;
        }
        Cmd::Kill { target } => {
            let () = client.call(Call::Kill(Target { target }))?;
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("fugue: {e:#}");
            ExitCode::FAILURE
        }
    }
}
