use std::{
    collections::BTreeMap,
    io::Read,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

use eggplant_agent::CancellationToken;

#[cfg(unix)]
use std::os::unix::process::CommandExt;

use super::{CommandError, CommandExecutor, CommandOutcome, CommandRequest, CommandResult};

const DEFAULT_OUTPUT_LIMIT: usize = 50 * 1024;
const WAIT_INTERVAL: Duration = Duration::from_millis(10);
const ENVIRONMENT_ALLOWLIST: &[&str] = &[
    "PATH", "HOME", "LANG", "LC_ALL", "TERM", "TMPDIR", "NO_COLOR",
];

#[derive(Debug)]
pub struct LocalCommandExecutor {
    output_limit: usize,
}

impl Default for LocalCommandExecutor {
    fn default() -> Self {
        Self {
            output_limit: DEFAULT_OUTPUT_LIMIT,
        }
    }
}

impl LocalCommandExecutor {
    pub fn with_output_limit(output_limit: usize) -> Self {
        Self { output_limit }
    }
}

impl CommandExecutor for LocalCommandExecutor {
    fn execute(
        &self,
        request: CommandRequest,
        cancellation: CancellationToken,
    ) -> Result<CommandResult, CommandError> {
        if cancellation.is_cancelled() {
            return Ok(CommandResult {
                outcome: CommandOutcome::Cancelled,
                output: String::new(),
                truncated: false,
            });
        }
        let mut child = spawn(&request)?;
        let (sender, receiver) = mpsc::channel();
        let stdout = spawn_reader(
            child.stdout.take().expect("stdout was piped"),
            sender.clone(),
        );
        let stderr = spawn_reader(child.stderr.take().expect("stderr was piped"), sender);
        let started = Instant::now();
        let mut output = OutputAccumulator {
            limit: self.output_limit,
            ..OutputAccumulator::default()
        };
        let outcome = wait_for_outcome(
            &mut child,
            &request,
            &cancellation,
            started,
            &receiver,
            &mut output,
        );
        if matches!(outcome, Ok(CommandOutcome::Exit(_))) {
            output.drain(&receiver, Duration::from_millis(50));
        }
        terminate_process_group(&mut child);
        let _status = child
            .wait()
            .map_err(|error| CommandError::Io(error.to_string()))?;
        stdout
            .join()
            .map_err(|_| CommandError::Io("stdout reader failed".to_string()))?;
        stderr
            .join()
            .map_err(|_| CommandError::Io("stderr reader failed".to_string()))?;
        output.drain(&receiver, Duration::ZERO);
        let (output, truncated) = output.finish();
        let outcome = outcome?;
        Ok(CommandResult {
            outcome,
            output,
            truncated,
        })
    }
}

fn spawn(request: &CommandRequest) -> Result<Child, CommandError> {
    let mut command = Command::new("/bin/sh");
    command
        .arg("-lc")
        .arg(&request.command)
        .current_dir(&request.cwd)
        .env_clear()
        .envs(execution_environment())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    command.process_group(0);
    command
        .spawn()
        .map_err(|error| CommandError::Spawn(error.to_string()))
}

fn execution_environment() -> BTreeMap<String, String> {
    ENVIRONMENT_ALLOWLIST
        .iter()
        .filter_map(|name| {
            std::env::var(name)
                .ok()
                .map(|value| (name.to_string(), value))
        })
        .collect()
}

fn spawn_reader<R: Read + Send + 'static>(
    mut reader: R,
    sender: mpsc::Sender<Vec<u8>>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut buffer = [0u8; 8192];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(read) => {
                    if sender.send(buffer[..read].to_vec()).is_err() {
                        break;
                    }
                }
            }
        }
    })
}

fn wait_for_outcome(
    child: &mut Child,
    request: &CommandRequest,
    cancellation: &CancellationToken,
    started: Instant,
    receiver: &mpsc::Receiver<Vec<u8>>,
    output: &mut OutputAccumulator,
) -> Result<CommandOutcome, CommandError> {
    loop {
        if cancellation.is_cancelled() {
            return Ok(CommandOutcome::Cancelled);
        }
        if started.elapsed() >= request.timeout {
            return Ok(CommandOutcome::TimedOut);
        }
        if let Some(status) = child
            .try_wait()
            .map_err(|error| CommandError::Io(error.to_string()))?
        {
            return Ok(CommandOutcome::Exit(status.code().unwrap_or(1)));
        }
        match receiver.recv_timeout(WAIT_INTERVAL) {
            Ok(chunk) => output.append(chunk),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                // The process may have closed its output before exiting; try_wait decides below.
            }
        }
    }
}

#[derive(Default)]
struct OutputAccumulator {
    bytes: Vec<u8>,
    truncated: bool,
    limit: usize,
}

impl OutputAccumulator {
    fn drain(&mut self, receiver: &mpsc::Receiver<Vec<u8>>, timeout: Duration) {
        if timeout.is_zero() {
            for chunk in receiver.try_iter() {
                self.append(chunk);
            }
            return;
        }
        while let Ok(chunk) = receiver.recv_timeout(timeout) {
            self.append(chunk);
        }
    }

    fn append(&mut self, chunk: Vec<u8>) {
        let remaining = self.limit.saturating_sub(self.bytes.len());
        let accepted = chunk.len().min(remaining);
        self.bytes.extend_from_slice(&chunk[..accepted]);
        self.truncated |= accepted < chunk.len();
    }

    fn finish(self) -> (String, bool) {
        (
            String::from_utf8_lossy(&self.bytes).into_owned(),
            self.truncated,
        )
    }
}

#[cfg(unix)]
fn terminate_process_group(child: &mut Child) {
    // The child was made a process-group leader. Negative PID addresses that group,
    // so descendants cannot keep output handles alive or continue after cancellation.
    unsafe {
        libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL);
    }
    let _ = child.kill();
}

#[cfg(not(unix))]
fn terminate_process_group(child: &mut Child) {
    let _ = child.kill();
}

#[cfg(test)]
mod tests;
