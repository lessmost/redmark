//! Process execution abstraction so git / rex calls can be faked in tests.

use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};

use anyhow::{Context, Result};

#[derive(Debug, Clone, Default)]
pub struct Output {
    pub status: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl Output {
    pub fn success(&self) -> bool {
        self.status == 0
    }
    pub fn stdout_str(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }
    pub fn stderr_str(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }
}

pub trait CommandRunner: Send + Sync {
    fn run(&self, program: &str, args: &[&str], cwd: &Path, stdin: Option<&[u8]>)
    -> Result<Output>;

    /// Read a prefix of stdout. In-memory runners can reuse their captured output.
    fn stream(&self, program: &str, args: &[&str], cwd: &Path) -> Result<Box<dyn Read>> {
        let out = self.run(program, args, cwd, None)?;
        anyhow::ensure!(out.success(), "{program} failed: {}", out.stderr_str());
        Ok(Box::new(io::Cursor::new(out.stdout)))
    }
}

/// Runs real processes.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemRunner;

impl CommandRunner for SystemRunner {
    fn run(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        stdin: Option<&[u8]>,
    ) -> Result<Output> {
        let mut cmd = Command::new(program);
        cmd.args(args)
            .current_dir(cwd)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            });
        let mut child = cmd
            .spawn()
            .with_context(|| format!("failed to spawn `{program}`"))?;
        if let Some(input) = stdin {
            let mut pipe = child.stdin.take().expect("stdin piped");
            let input = input.to_vec();
            // Write on a thread so large inputs can't deadlock against stdout.
            std::thread::spawn(move || {
                let _ = pipe.write_all(&input);
            });
        }
        let out = child.wait_with_output()?;
        Ok(Output {
            status: out.status.code().unwrap_or(-1),
            stdout: out.stdout,
            stderr: out.stderr,
        })
    }

    fn stream(&self, program: &str, args: &[&str], cwd: &Path) -> Result<Box<dyn Read>> {
        let child = Command::new(program)
            .args(args)
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("failed to spawn `{program}`"))?;
        Ok(Box::new(ProcessReader(child)))
    }
}

struct ProcessReader(Child);

impl Read for ProcessReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.0.stdout.as_mut().expect("stdout piped").read(buf)?;
        if n == 0 && !buf.is_empty() && !self.0.wait()?.success() {
            return Err(io::Error::other("command failed while streaming stdout"));
        }
        Ok(n)
    }
}

impl Drop for ProcessReader {
    fn drop(&mut self) {
        // A consumer can finish well before EOF. Never wait on a full pipe.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
