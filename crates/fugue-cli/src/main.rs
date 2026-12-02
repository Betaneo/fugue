mod skills;

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use fugue_protocol::{
    Answer, AskParams, Call, CheckParams, ConductorParams, Hello, Link, NoteCreateParams,
    NoteDeleteParams, NoteEditParams, NoteImportParams, NoteInfo, NoteName, NoteReadParams,
    NoteStackParams, NoteStyleParams, NoteText, NoteWriteParams, Outcome, Peers, Request, Response,
    RoleAssignParams, RoleDeleteParams, RoleEditParams, RoleInfo, RoleName, RoleParams, Screen,
    SendParams, SpawnParams, StackInfo, Target, TerminalInfo, TerminalStatus, decode_escapes,
};
use serde::de::DeserializeOwned;
use serde_json::json;

const TIMED_OUT: u8 = 2;
const TERMINAL_EXITED: u8 = 3;

#[derive(Parser)]
#[command(name = "fugue", version, about = "talk to the fugue daemon")]
struct Cli {
    #[arg(
        long,
        env = fugue_protocol::ENV_SOCKET,
        global = true,
        help = "daemon socket [default: $XDG_RUNTIME_DIR/fugue/fugue.sock]"
    )]
    socket: Option<PathBuf>,

    #[arg(
        long,
        global = true,
        help = "print machine-readable json instead of text"
    )]
    json: bool,

    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    #[command(about = "check that the daemon is reachable and speaks our protocol")]
    Ping,
    #[command(
        about = "list yourself and what you can reach (every terminal when run outside fugue)"
    )]
    List,
    #[command(
        about = "ask a terminal something and wait until it is done (exit 3 if it exits first)"
    )]
    Ask {
        #[arg(required_unless_present = "batch", help = "terminal to ask")]
        target: Option<String>,
        #[arg(required_unless_present = "batch", help = "the prompt")]
        prompt: Option<String>,
        #[arg(
            long,
            conflicts_with_all = ["target", "prompt"],
            help = "ask several terminals in parallel: '{\"name\": \"prompt\", …}'"
        )]
        batch: Option<String>,
        #[arg(
            long,
            help = "milliseconds of silence that mean the terminal is done [default: 3000]"
        )]
        quiet_ms: Option<u64>,
        #[arg(
            long,
            help = "give up after this many seconds and print what is there (exit 2)"
        )]
        timeout: Option<f64>,
        #[arg(
            long,
            help = "print the whole visible screen instead of just the answer"
        )]
        screen: bool,
    },
    #[command(about = "print what a terminal is currently showing")]
    Check {
        target: String,
        #[arg(long, short = 'n', help = "only the last n non-blank lines")]
        lines: Option<usize>,
    },
    #[command(about = "type text into a terminal, followed by enter")]
    Send {
        target: String,
        text: String,
        #[arg(
            long,
            help = "send text verbatim after decoding escapes (\\n \\r \\t \\e \\\\ \\xNN), no enter added"
        )]
        raw: bool,
    },
    #[command(about = "start a terminal running command (default: your login shell)")]
    Spawn {
        name: String,
        #[arg(long, help = "working directory [default: current directory]")]
        cwd: Option<PathBuf>,
        #[arg(long, help = "start it with this role")]
        role: Option<String>,
        #[arg(last = true)]
        command: Vec<String>,
    },
    #[command(about = "(conductor) start a teammate connected to you")]
    Recruit {
        name: String,
        #[arg(long, help = "working directory [default: current directory]")]
        dir: Option<PathBuf>,
        #[arg(long, help = "start it with this role")]
        role: Option<String>,
        #[arg(last = true)]
        command: Vec<String>,
    },
    #[command(about = "(conductor) connect two terminals, notes or stacks")]
    Connect { a: String, b: String },
    #[command(about = "(conductor) remove the connection between two nodes")]
    Disconnect { a: String, b: String },
    #[command(about = "(conductor) stop a teammate and remove it")]
    Dismiss { target: String },
    #[command(about = "stop a terminal and remove it")]
    Kill { target: String },
    #[command(
        subcommand,
        about = "reusable job descriptions given to agents when they start"
    )]
    Role(RoleCmd),
    #[command(subcommand, about = "shared markdown notes and stacks on the canvas")]
    Note(NoteCmd),
    #[command(subcommand, about = "teach agent clis how to use fugue")]
    Skills(SkillsCmd),
    #[command(about = "promote or demote a conductor (people only, not agents)")]
    Conductor {
        target: String,
        #[arg(value_parser = ["on", "off"])]
        state: String,
    },
}

#[derive(Subcommand)]
enum SkillsCmd {
    #[command(about = "print the guide agents receive")]
    Show,
    #[command(
        about = "install the guide for agent clis (claude skill, AGENTS.md / GEMINI.md blocks)"
    )]
    Install {
        #[arg(
            long = "agent",
            value_enum,
            help = "only these agents [default: every agent installed here]"
        )]
        agents: Vec<skills::Agent>,
        #[arg(
            long,
            help = "write even for agents whose config directory does not exist"
        )]
        force: bool,
    },
    #[command(about = "remove what install wrote, leaving the rest of each file alone")]
    Uninstall {
        #[arg(long = "agent", value_enum, help = "only these agents [default: all]")]
        agents: Vec<skills::Agent>,
    },
}

#[derive(Subcommand)]
enum NoteCmd {
    #[command(about = "list notes and stacks you can reach")]
    List,
    #[command(about = "create a note (connected to you when run inside fugue)")]
    Create {
        #[arg(default_value = "", help = "initial markdown content")]
        content: String,
        #[arg(long, help = "fixed name (without it, the first line names the note)")]
        name: Option<String>,
        #[arg(long, help = "file the note into this stack (created if missing)")]
        stack: Option<String>,
        #[arg(long, help = "yellow, green, blue, pink, purple or gray")]
        color: Option<String>,
    },
    #[command(about = "import a .md or .txt file as a linked (or copied) note")]
    Import {
        file: PathBuf,
        #[arg(long, help = "copy the file into fugue instead of linking it")]
        copy: bool,
        #[arg(long, help = "fixed name for the note")]
        name: Option<String>,
        #[arg(long, help = "file the note into this stack (created if missing)")]
        stack: Option<String>,
        #[arg(long, help = "yellow, green, blue, pink, purple or gray")]
        color: Option<String>,
    },
    #[command(about = "read a note with 1-based line numbers")]
    Read {
        name: String,
        #[arg(help = "1-based starting line")]
        offset: Option<usize>,
        #[arg(help = "maximum number of lines to show")]
        limit: Option<usize>,
    },
    #[command(about = "replace a note's entire content")]
    Write { name: String, content: String },
    #[command(about = "replace text that appears once in a note (or every match with --all)")]
    Edit {
        name: String,
        old: String,
        new: String,
        #[arg(
            long,
            help = "replace every occurrence instead of refusing ambiguous matches"
        )]
        all: bool,
    },
    #[command(about = "rename, recolour, lock or unlock a note")]
    Style {
        name: String,
        #[arg(long, help = "give the note a new fixed name")]
        rename: Option<String>,
        #[arg(long, help = "yellow, green, blue, pink, purple or gray")]
        color: Option<String>,
        #[arg(long, conflicts_with = "unlock", help = "prevent writes (people only)")]
        lock: bool,
        #[arg(
            long,
            conflicts_with = "lock",
            help = "allow writes again (people only)"
        )]
        unlock: bool,
    },
    #[command(about = "file a note into a stack (created if missing)")]
    Stack {
        name: String,
        #[arg(help = "stack name [default: the note's own name]")]
        stack: Option<String>,
    },
    #[command(about = "remove a note from its stack")]
    Unstack { name: String },
    #[command(about = "delete a note or an entire stack")]
    Delete {
        #[arg(required_unless_present = "stack", conflicts_with = "stack")]
        name: Option<String>,
        #[arg(
            long,
            conflicts_with = "name",
            help = "delete every note in this stack"
        )]
        stack: Option<String>,
    },
}

#[derive(Subcommand)]
enum RoleCmd {
    #[command(about = "list roles and who uses them")]
    List,
    #[command(about = "print a role's prompt")]
    Show { name: String },
    #[command(about = "(conductor) add a role")]
    Create { name: String, prompt: String },
    #[command(about = "(conductor) replace a role's prompt")]
    Write { name: String, prompt: String },
    #[command(about = "(conductor) replace text that appears once in a role's prompt")]
    Edit {
        name: String,
        old: String,
        new: String,
    },
    #[command(about = "(conductor) delete a role")]
    Delete {
        name: String,
        #[arg(
            long,
            help = "delete it even if terminals use it, and unassign it from them"
        )]
        force: bool,
    },
    #[command(about = "(conductor) give a terminal a role and restart it with it")]
    Assign {
        target: String,
        #[arg(required_unless_present = "none")]
        role: Option<String>,
        #[arg(long, conflicts_with = "role", help = "clear the terminal's role")]
        none: bool,
    },
}

struct Client {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    next_id: u64,
    caller: Option<String>,
}

impl Client {
    fn connect(path: &Path) -> Result<Self> {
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
            caller: std::env::var(fugue_protocol::ENV_TERMINAL_ID)
                .ok()
                .filter(|id| !id.is_empty()),
        })
    }

    fn call<T: DeserializeOwned>(&mut self, call: Call) -> Result<T> {
        let id = self.next_id;
        self.next_id += 1;
        let mut line = serde_json::to_vec(&Request {
            id,
            caller: self.caller.clone(),
            call,
        })?;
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

fn describe(info: &TerminalInfo) -> String {
    let status = match info.status {
        TerminalStatus::Running => "running".to_owned(),
        TerminalStatus::Exited { code: Some(c) } => format!("exited {c}"),
        TerminalStatus::Exited { code: None } => "exited".to_owned(),
    };
    let command = if info.command.is_empty() {
        "<shell>".to_owned()
    } else {
        info.command.join(" ")
    };
    let conductor = if info.is_conductor {
        " · conductor"
    } else {
        ""
    };
    let role = info
        .role
        .as_deref()
        .map(|r| format!(" · role {r}"))
        .unwrap_or_default();
    format!(
        "{}{conductor}{role}\n  {status} · {command} · {}",
        info.name,
        info.cwd.display()
    )
}

fn ask_params(
    target: &str,
    prompt: &str,
    quiet_ms: Option<u64>,
    timeout: Option<f64>,
) -> AskParams {
    AskParams {
        target: target.to_owned(),
        prompt: prompt.to_owned(),
        quiet_ms,
        timeout_ms: timeout.map(|secs| (secs * 1000.0) as u64),
    }
}

fn ask_batch(
    socket: &Path,
    batch: &str,
    quiet_ms: Option<u64>,
    timeout: Option<f64>,
) -> Result<bool> {
    let prompts: BTreeMap<String, String> =
        serde_json::from_str(batch).context("--batch expects a json object of name → prompt")?;
    if prompts.is_empty() {
        bail!("--batch needs at least one terminal");
    }
    let handles: Vec<_> = prompts
        .into_iter()
        .map(|(name, prompt)| {
            let socket = socket.to_path_buf();
            thread::spawn(move || {
                let answer = Client::connect(&socket).and_then(|mut client| {
                    client.call::<Answer>(Call::Ask(ask_params(&name, &prompt, quiet_ms, timeout)))
                });
                (name, answer)
            })
        })
        .collect();

    let mut timed_out = false;
    let results: Vec<_> = handles
        .into_iter()
        .map(|handle| match handle.join().expect("ask thread panicked") {
            (name, Ok(answer)) => {
                timed_out |= answer.timed_out;
                json!({ "name": name, "output": answer.answer, "timed_out": answer.timed_out })
            }
            (name, Err(e)) => json!({ "name": name, "error": format!("{e:#}") }),
        })
        .collect();
    print_json(&results)?;
    Ok(timed_out)
}

fn run(cli: Cli) -> Result<ExitCode> {
    let socket = cli
        .socket
        .unwrap_or_else(fugue_protocol::default_socket_path);

    if let Cmd::Ask {
        batch: Some(batch),
        quiet_ms,
        timeout,
        ..
    } = &cli.cmd
    {
        let timed_out = ask_batch(&socket, batch, *quiet_ms, *timeout)?;
        return Ok(if timed_out {
            ExitCode::from(TIMED_OUT)
        } else {
            ExitCode::SUCCESS
        });
    }

    if let Cmd::Skills(cmd) = cli.cmd {
        return run_skills(cmd);
    }

    let mut client = Client::connect(&socket)?;
    match cli.cmd {
        Cmd::Ping => {
            let hello: Hello = client.call(Call::Hello)?;
            if hello.protocol_version != fugue_protocol::PROTOCOL_VERSION {
                bail!(
                    "daemon speaks protocol v{}, this cli speaks v{}",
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
        Cmd::List if client.caller.is_some() => {
            let peers: Peers = client.call(Call::Peers)?;
            if cli.json {
                print_json(&peers)?;
                return Ok(ExitCode::SUCCESS);
            }
            println!("you: {}", describe(&peers.you));
            if peers.reachable.is_empty() && peers.notes.is_empty() && peers.stacks.is_empty() {
                println!(
                    "\nno connections yet; a conductor or a person can connect you to others."
                );
            } else {
                if !peers.reachable.is_empty() {
                    println!("\nreachable:");
                    for t in &peers.reachable {
                        println!("{}", describe(t));
                    }
                }
                print_notes_and_stacks(&peers.notes, &peers.stacks);
            }
        }
        Cmd::List => {
            let terms: Vec<TerminalInfo> = client.call(Call::List)?;
            if cli.json {
                print_json(&terms)?;
                return Ok(ExitCode::SUCCESS);
            }
            if terms.is_empty() {
                println!("(no terminals)");
            }
            for t in &terms {
                println!("{}", describe(t));
            }
        }
        Cmd::Ask {
            target,
            prompt,
            quiet_ms,
            timeout,
            screen,
            ..
        } => {
            let target = target.expect("clap requires a target without --batch");
            let prompt = prompt.expect("clap requires a prompt without --batch");
            let answer: Answer =
                client.call(Call::Ask(ask_params(&target, &prompt, quiet_ms, timeout)))?;
            if cli.json {
                print_json(&answer)?;
            } else {
                println!(
                    "{}",
                    if screen {
                        &answer.screen
                    } else {
                        &answer.answer
                    }
                );
                if answer.exited {
                    eprintln!("fugue: terminal `{}` exited while answering", answer.name);
                }
            }
            if answer.timed_out {
                eprintln!(
                    "fugue: `{}` was still busy at the timeout; don't resend, run `fugue check {}` later",
                    answer.name, answer.name
                );
                return Ok(ExitCode::from(TIMED_OUT));
            }
            if answer.exited {
                return Ok(ExitCode::from(TERMINAL_EXITED));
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
        Cmd::Spawn {
            name,
            cwd,
            role,
            command,
        }
        | Cmd::Recruit {
            name,
            dir: cwd,
            role,
            command,
        } => {
            let cwd = match cwd {
                Some(c) => std::path::absolute(c)?,
                None => std::env::current_dir()?,
            };
            let info: TerminalInfo = client.call(Call::Spawn(SpawnParams {
                name,
                command,
                cwd: Some(cwd),
                size: None,
                role,
            }))?;
            if cli.json {
                print_json(&info)?;
            } else {
                println!("{}", info.name);
            }
        }
        Cmd::Connect { a, b } => {
            let () = client.call(Call::Connect(Link {
                a: a.clone(),
                b: b.clone(),
            }))?;
            println!("connected `{a}` ↔ `{b}`");
        }
        Cmd::Disconnect { a, b } => {
            let () = client.call(Call::Disconnect(Link {
                a: a.clone(),
                b: b.clone(),
            }))?;
            println!("disconnected `{a}` and `{b}`");
        }
        Cmd::Dismiss { target } | Cmd::Kill { target } => {
            let () = client.call(Call::Kill(Target { target }))?;
        }
        Cmd::Role(cmd) => return run_role(&mut client, cmd, cli.json),
        Cmd::Note(cmd) => return run_note(&mut client, cmd, cli.json),
        Cmd::Skills(_) => unreachable!("skills run before connecting to the daemon"),
        Cmd::Conductor { target, state } => {
            let info: TerminalInfo = client.call(Call::SetConductor(ConductorParams {
                target,
                enabled: state == "on",
            }))?;
            println!(
                "`{}` is {}",
                info.name,
                if info.is_conductor {
                    "the conductor"
                } else {
                    "no longer a conductor"
                }
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn run_skills(cmd: SkillsCmd) -> Result<ExitCode> {
    let locations = skills::Locations::from_env()?;
    let pick = |agents: Vec<skills::Agent>| {
        if agents.is_empty() {
            skills::ALL_AGENTS.to_vec()
        } else {
            agents
        }
    };
    let outcomes = match cmd {
        SkillsCmd::Show => {
            print!("{}", skills::GUIDE);
            return Ok(ExitCode::SUCCESS);
        }
        SkillsCmd::Install { agents, force } => {
            let explicit = !agents.is_empty();
            skills::install(&locations, &pick(agents), !(force || explicit))?
        }
        SkillsCmd::Uninstall { agents } => skills::uninstall(&locations, &pick(agents))?,
    };
    if outcomes.is_empty() {
        println!("nothing to do");
    }
    for outcome in outcomes {
        match outcome {
            skills::Outcome::Written(path) => println!("wrote {}", path.display()),
            skills::Outcome::Removed(path) => println!("removed fugue from {}", path.display()),
            skills::Outcome::Skipped { agent, reason } => {
                println!("skipped {agent:?}: {reason}")
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn print_role(role: &RoleInfo) {
    let users = if role.used_by.is_empty() {
        "unused".to_owned()
    } else {
        format!("used by {}", role.used_by.join(", "))
    };
    let first = role.prompt.lines().next().unwrap_or_default();
    println!("{} — {first} ({users})", role.name);
}

fn run_role(client: &mut Client, cmd: RoleCmd, json: bool) -> Result<ExitCode> {
    let changed: Option<RoleInfo> = match cmd {
        RoleCmd::List => {
            let roles: Vec<RoleInfo> = client.call(Call::Roles)?;
            if json {
                print_json(&roles)?;
            } else if roles.is_empty() {
                println!("(no roles) — add one with `fugue role create NAME PROMPT`");
            } else {
                roles.iter().for_each(print_role);
            }
            None
        }
        RoleCmd::Show { name } => {
            let role: RoleInfo = client.call(Call::RoleShow(RoleName { name }))?;
            if json {
                print_json(&role)?;
            } else {
                println!("{}\n\n{}", role.name, role.prompt);
            }
            None
        }
        RoleCmd::Create { name, prompt } => {
            Some(client.call(Call::RoleCreate(RoleParams { name, prompt }))?)
        }
        RoleCmd::Write { name, prompt } => {
            Some(client.call(Call::RoleWrite(RoleParams { name, prompt }))?)
        }
        RoleCmd::Edit { name, old, new } => {
            Some(client.call(Call::RoleEdit(RoleEditParams { name, old, new }))?)
        }
        RoleCmd::Delete { name, force } => {
            let () = client.call(Call::RoleDelete(RoleDeleteParams {
                name: name.clone(),
                force,
            }))?;
            println!("deleted role `{name}`");
            None
        }
        RoleCmd::Assign { target, role, none } => {
            let role = if none { None } else { role };
            let info: TerminalInfo =
                client.call(Call::RoleAssign(RoleAssignParams { target, role }))?;
            match &info.role {
                Some(role) => println!("`{}` restarted with role `{role}`", info.name),
                None => println!("`{}` restarted without a role", info.name),
            }
            None
        }
    };
    if let Some(role) = changed {
        if json {
            print_json(&role)?;
        } else {
            print_role(&role);
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn describe_note(note: &NoteInfo) -> String {
    let mut tags = vec![note.color.as_str()];
    if note.locked {
        tags.push("locked");
    }
    let linked = note
        .linked_file
        .as_ref()
        .map(|p| format!(" · linked {}", p.display()))
        .unwrap_or_default();
    let by = note
        .updated_by
        .as_deref()
        .map(|who| format!(" · edited by {who}"))
        .unwrap_or_default();
    format!("{} ({}){linked}{by}", note.name, tags.join(", "))
}

fn print_notes_and_stacks(notes: &[NoteInfo], stacks: &[StackInfo]) {
    let loose: Vec<&NoteInfo> = notes.iter().filter(|n| n.stack_id.is_none()).collect();
    if !loose.is_empty() {
        println!("\nnotes:");
        for note in loose {
            println!("  {}", describe_note(note));
        }
    }
    if !stacks.is_empty() {
        println!("\nstacks:");
        for stack in stacks {
            let members: Vec<&NoteInfo> = notes
                .iter()
                .filter(|n| n.stack_id.as_deref() == Some(stack.id.as_str()))
                .collect();
            println!("  {} ({})", stack.name, members.len());
            for note in members {
                println!("    {}", describe_note(note));
            }
        }
    }
}

fn run_note(client: &mut Client, cmd: NoteCmd, json: bool) -> Result<ExitCode> {
    let changed: Option<NoteInfo> = match cmd {
        NoteCmd::List => {
            let notes: Vec<NoteInfo> = client.call(Call::Notes)?;
            let stacks: Vec<StackInfo> = client.call(Call::Stacks)?;
            if json {
                print_json(&json!({ "notes": notes, "stacks": stacks }))?;
            } else if notes.is_empty() && stacks.is_empty() {
                println!("(no notes) — add one with `fugue note create \"# Title\"`");
            } else {
                let loose: Vec<&NoteInfo> = notes.iter().filter(|n| n.stack_id.is_none()).collect();
                for note in loose {
                    println!("{}", describe_note(note));
                }
                for stack in &stacks {
                    let members: Vec<&NoteInfo> = notes
                        .iter()
                        .filter(|n| n.stack_id.as_deref() == Some(stack.id.as_str()))
                        .collect();
                    println!("stack {} ({})", stack.name, members.len());
                    for note in members {
                        println!("  {}", describe_note(note));
                    }
                }
            }
            None
        }
        NoteCmd::Create {
            content,
            name,
            stack,
            color,
        } => Some(client.call(Call::NoteCreate(NoteCreateParams {
            content,
            name,
            color,
            stack,
        }))?),
        NoteCmd::Import {
            file,
            copy,
            name,
            stack,
            color,
        } => {
            let path = std::path::absolute(file)?;
            Some(client.call(Call::NoteImport(NoteImportParams {
                path,
                copy,
                name,
                color,
                stack,
            }))?)
        }
        NoteCmd::Read {
            name,
            offset,
            limit,
        } => {
            let text: NoteText = client.call(Call::NoteRead(NoteReadParams {
                name,
                offset,
                limit,
            }))?;
            if json {
                print_json(&text)?;
            } else {
                println!("{}", text.numbered);
            }
            None
        }
        NoteCmd::Write { name, content } => {
            Some(client.call(Call::NoteWrite(NoteWriteParams { name, content }))?)
        }
        NoteCmd::Edit {
            name,
            old,
            new,
            all,
        } => Some(client.call(Call::NoteEdit(NoteEditParams {
            name,
            old,
            new,
            all,
        }))?),
        NoteCmd::Style {
            name,
            rename,
            color,
            lock,
            unlock,
        } => {
            let locked = if lock {
                Some(true)
            } else if unlock {
                Some(false)
            } else {
                None
            };
            if rename.is_none() && color.is_none() && locked.is_none() {
                bail!("pass at least one of --rename, --color, --lock or --unlock");
            }
            Some(client.call(Call::NoteStyle(NoteStyleParams {
                name,
                rename,
                color,
                locked,
            }))?)
        }
        NoteCmd::Stack { name, stack } => {
            Some(client.call(Call::NoteStack(NoteStackParams { name, stack }))?)
        }
        NoteCmd::Unstack { name } => Some(client.call(Call::NoteUnstack(NoteName { name }))?),
        NoteCmd::Delete { name, stack } => {
            let deleted: Vec<String> =
                client.call(Call::NoteDelete(NoteDeleteParams { name, stack }))?;
            if json {
                print_json(&deleted)?;
            } else if deleted.is_empty() {
                println!("deleted");
            } else {
                println!("deleted {}", deleted.join(", "));
            }
            None
        }
    };
    if let Some(note) = changed {
        if json {
            print_json(&note)?;
        } else {
            println!("{}", note.name);
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("fugue: {e:#}");
            ExitCode::FAILURE
        }
    }
}
