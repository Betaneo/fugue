use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use fugue_protocol::Answer;

use crate::terminal::Terminal;

pub const DEFAULT_QUIET: Duration = Duration::from_millis(3_000);
const ECHO_WAIT: Duration = Duration::from_millis(300);
const ECHO_SETTLE: Duration = Duration::from_millis(100);
const ECHO_SETTLE_LIMIT: Duration = Duration::from_millis(1_000);
const ENTER_CONFIRM: Duration = Duration::from_millis(500);
const ENTER_RETRIES: usize = 2;
const POLL: Duration = Duration::from_millis(50);
const PASTE_START: &[u8] = b"\x1b[200~";
const PASTE_END: &[u8] = b"\x1b[201~";
const ENTER: &[u8] = b"\r";
const PROMPT_ANCHOR_CHARS: usize = 40;

pub struct AskOptions {
    pub quiet: Duration,
    pub timeout: Option<Duration>,
}

pub async fn ask_terminal(
    term: Arc<Terminal>,
    prompt: &str,
    options: AskOptions,
) -> Result<Answer> {
    let started = Instant::now();
    let deadline = options.timeout.map(|t| started + t);
    let turn = run_until(deadline, term.ask_lock().lock()).await;
    // without a turn nothing was typed, so there is no mark and the answer is read off the screen
    let mark = turn.as_ref().and_then(|_| term.line_mark());
    let exited = if turn.is_some() {
        run_until(deadline, type_and_wait(&term, prompt, options.quiet))
            .await
            .transpose()?
    } else {
        None
    };

    Ok(Answer {
        name: term.name.clone(),
        answer: extract_answer(&term.text_since(mark), prompt),
        screen: term.screen(None).text,
        elapsed_ms: started.elapsed().as_millis() as u64,
        timed_out: exited.is_none(),
        exited: exited.unwrap_or(false),
    })
}

async fn run_until<F: Future>(deadline: Option<Instant>, work: F) -> Option<F::Output> {
    match deadline {
        Some(deadline) => tokio::time::timeout_at(deadline.into(), work).await.ok(),
        None => Some(work.await),
    }
}

async fn type_and_wait(term: &Arc<Terminal>, prompt: &str, quiet: Duration) -> Result<bool> {
    let before = term.activity();
    type_into(term, wrap_prompt(prompt, before.wants_bracketed_paste)).await?;
    if wait_for_output_after(term, before.output_seq, ECHO_WAIT).await {
        wait_for_settle(term).await;
    }
    let submitted = submit(term).await?;
    Ok(wait_until_quiet(term, submitted, quiet).await)
}

// a program that is not reading its input blocks the write, which must not hold an async worker
async fn type_into(term: &Arc<Terminal>, data: Vec<u8>) -> Result<()> {
    let term = Arc::clone(term);
    tokio::task::spawn_blocking(move || term.write(&data)).await?
}

fn wrap_prompt(prompt: &str, bracketed: bool) -> Vec<u8> {
    if !bracketed {
        return prompt.as_bytes().to_vec();
    }
    [PASTE_START, prompt.as_bytes(), PASTE_END].concat()
}

async fn submit(term: &Arc<Terminal>) -> Result<Instant> {
    let mut sent_at = Instant::now();
    let mut seq = term.activity().output_seq;
    type_into(term, ENTER.to_vec()).await?;
    for _ in 0..ENTER_RETRIES {
        if wait_for_output_after(term, seq, ENTER_CONFIRM).await {
            break;
        }
        seq = term.activity().output_seq;
        sent_at = Instant::now();
        type_into(term, ENTER.to_vec()).await?;
    }
    Ok(sent_at)
}

async fn wait_for_output_after(term: &Terminal, seq: u64, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    loop {
        let activity = term.activity();
        if activity.output_seq != seq || !activity.is_running {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(POLL).await;
    }
}

// agents treat an enter that arrives on the heels of typed text as part of a paste, so let the echo finish first
async fn wait_for_settle(term: &Terminal) {
    let deadline = Instant::now() + ECHO_SETTLE_LIMIT;
    while Instant::now() < deadline {
        let activity = term.activity();
        if !activity.is_running || activity.last_output.elapsed() >= ECHO_SETTLE {
            return;
        }
        tokio::time::sleep(POLL).await;
    }
}

async fn wait_until_quiet(term: &Terminal, submitted: Instant, quiet: Duration) -> bool {
    loop {
        let activity = term.activity();
        if !activity.is_running {
            return true;
        }
        if activity.last_output.max(submitted).elapsed() >= quiet {
            return false;
        }
        tokio::time::sleep(POLL).await;
    }
}

pub fn extract_answer(screen: &str, prompt: &str) -> String {
    let lines: Vec<&str> = screen.lines().collect();
    let anchor: String = prompt
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("")
        .chars()
        .take(PROMPT_ANCHOR_CHARS)
        .collect();

    let start = if anchor.is_empty() {
        0
    } else {
        lines
            .iter()
            .rposition(|line| line.contains(&anchor))
            .map_or(0, |i| i + 1 + prompt.lines().count().saturating_sub(1))
    };

    let mut body: Vec<&str> = Vec::new();
    for line in lines.get(start.min(lines.len())..).unwrap_or_default() {
        let line = line.trim_end();
        if is_decoration(line) {
            if body.iter().any(|l| !l.is_empty()) {
                break;
            }
            continue;
        }
        if line.is_empty() && body.last().is_some_and(|l| l.is_empty()) {
            continue;
        }
        body.push(line);
    }
    let end = body
        .iter()
        .rposition(|l| !l.is_empty())
        .map_or(0, |i| i + 1);
    let first = body[..end]
        .iter()
        .position(|l| !l.is_empty())
        .unwrap_or(end);
    body[first..end].join("\n")
}

fn is_decoration(line: &str) -> bool {
    let trimmed = line.trim();
    !trimmed.is_empty()
        && trimmed
            .chars()
            .all(|c| matches!(c, '─'..='╿' | '▀'..='▟' | '-' | '='))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answer_is_what_follows_the_echoed_prompt() {
        let screen = "/tmp ❯ ls\nold\n/tmp ❯ echo hi\nhi\n\n/tmp ❯";
        assert_eq!(extract_answer(screen, "echo hi"), "hi\n\n/tmp ❯");
    }

    #[test]
    fn the_last_echo_wins() {
        let screen = "❯ status\nbusy\n❯ status\nidle";
        assert_eq!(extract_answer(screen, "status"), "idle");
    }

    #[test]
    fn multi_line_prompts_skip_their_own_lines() {
        let screen = "❯ line one\n  line two\nanswer";
        assert_eq!(extract_answer(screen, "line one\nline two"), "answer");
    }

    #[test]
    fn the_answer_ends_at_the_input_box() {
        let screen =
            "❯ who are you?\n● FUGUE\n\n✻ done\n\n\n\n────────────\n❯ \n────────────\n  footer";
        assert_eq!(extract_answer(screen, "who are you?"), "● FUGUE\n\n✻ done");
    }

    #[test]
    fn rules_before_the_answer_are_skipped() {
        let screen = "> who are you?\n────\n\n  REVISOR\n\n────\n> ";
        assert_eq!(extract_answer(screen, "who are you?"), "  REVISOR");
    }

    #[test]
    fn missing_echo_falls_back_to_the_whole_screen() {
        assert_eq!(extract_answer("\n a\n b\n", "not there"), " a\n b");
    }

    #[test]
    fn long_prompts_match_on_their_start() {
        let prompt = "x".repeat(200);
        let screen = format!("❯ {}…\nok", "x".repeat(60));
        assert_eq!(extract_answer(&screen, &prompt), "ok");
    }

    #[test]
    fn bracketed_paste_wraps_the_prompt() {
        assert_eq!(wrap_prompt("hi", false), b"hi");
        assert_eq!(wrap_prompt("hi", true), b"\x1b[200~hi\x1b[201~");
    }
}
