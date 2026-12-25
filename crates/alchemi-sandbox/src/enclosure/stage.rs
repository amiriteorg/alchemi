//! Alchemi's own side of a stage: start a supervisor, hand over the snapshot
//! and wait for the reply.
use super::{COMMAND, Enclosure};
use crate::{ProcessDeadline, deadline, reply};
use anyhow::{Context, Result};
use std::{
    io::Write,
    os::unix::process::CommandExt,
    process::{Child, Command, ExitStatus, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

/// How long a supervisor gets to clean up. It needs far less.
const GRACE: Duration = Duration::from_secs(12);

fn ended(child: &mut Child, until: Instant) -> Result<Option<ExitStatus>> {
    loop {
        let status = child.try_wait()?;
        if status.is_some() || Instant::now() >= until {
            return Ok(status);
        }
        thread::sleep(Duration::from_millis(5));
    }
}

pub(super) fn start(
    enclosure: &Enclosure,
    data: &str,
    stage: &str,
    limit: u64,
) -> Result<(ExitStatus, Vec<u8>)> {
    let deadline = deadline(stage);
    let until = Instant::now() + deadline;
    // This very program, even if somebody replaces the file meanwhile.
    let mut child = Command::new("/proc/self/exe")
        // The name in a list of processes.
        .arg0("alchemi")
        .env_clear()
        .args([COMMAND, stage, &enclosure.image])
        .arg(&enclosure.file)
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(if limit > 0 {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        // A signal from the terminal ends Alchemi. The supervisor then sees
        // the pipe close and cleans up.
        .process_group(0)
        .spawn()?;
    // If one of these threads can't start, the pipe closes as well.
    let bytes = child.stdout.take().map(|pipe| reply(pipe, limit));
    let bytes = bytes.transpose()?;
    let mut pipe = child.stdin.take().context("expected a pipe")?;
    let data = data.as_bytes().to_vec();
    let (sender, lifeline) = mpsc::channel();
    thread::Builder::new().spawn(move || {
        let length = (data.len() as u64).to_le_bytes();
        if pipe.write_all(&length).is_ok() && pipe.write_all(&data).is_ok() {
            // The pipe stays open in there until this stage is over.
            let _ = sender.send(pipe);
        }
    })?;
    let status = ended(&mut child, until);
    if let Ok(Some(status)) = status {
        let bytes = match bytes {
            Some(receiver) => receiver
                .recv_timeout(until.saturating_duration_since(Instant::now()))
                .context("incomplete or excessive sandbox output")?,
            None => Vec::new(),
        };
        return Ok((status, bytes));
    }
    drop(lifeline);
    if !matches!(ended(&mut child, Instant::now() + GRACE), Ok(Some(_))) {
        // It leaves its folder to the next stage and its processes to the
        // end of the machine.
        let _ = child.kill();
        let _ = child.wait();
    }
    status?;
    Err(ProcessDeadline(deadline).into())
}
