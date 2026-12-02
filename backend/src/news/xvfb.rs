//! Ephemeral `Xvfb` when `DISPLAY` is unset (headful Chromium for `LinkedIn`).

use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};

const START_TIMEOUT: Duration = Duration::from_secs(5);

pub(super) struct Xvfb {
    child: Child,
    display: String,
}

impl Xvfb {
    /// Start `Xvfb` and return the assigned `DISPLAY` value (for example `:99`).
    pub(super) async fn start() -> Result<Self, String> {
        let mut child = Command::new("Xvfb")
            .args([
                "-displayfd",
                "1",
                "-ac",
                "-screen",
                "0",
                "1280x1024x24",
                "-nolisten",
                "tcp",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .process_group(0)
            .spawn()
            .map_err(|err| format!("Xvfb start failed: {err}"))?;
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| "Xvfb stdout unavailable".to_string())?;
        let display_number = tokio::time::timeout(START_TIMEOUT, read_displayfd(&mut stdout))
            .await
            .map_err(|_| "Xvfb display assignment timed out".to_string())??;
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!("Xvfb exited during startup: {status}"));
        }
        Ok(Self {
            child,
            display: format!(":{display_number}"),
        })
    }

    pub(super) fn display(&self) -> &str {
        &self.display
    }

    pub(super) async fn stop(&mut self) -> Result<(), String> {
        if let Some(pid) = self.child.id() {
            // Best-effort: tear down the whole process group (Xvfb helpers).
            let _ = Command::new("kill")
                .args(["-TERM", &format!("-{pid}")])
                .status()
                .await;
        }
        match self.child.try_wait() {
            Ok(Some(_)) => Ok(()),
            Ok(None) => self
                .child
                .kill()
                .await
                .map_err(|err| format!("Xvfb shutdown failed: {err}")),
            Err(err) => Err(format!("Xvfb status failed: {err}")),
        }
    }
}

async fn read_displayfd<R: AsyncReadExt + Unpin>(stdout: &mut R) -> Result<String, String> {
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        stdout
            .read_exact(&mut byte)
            .await
            .map_err(|err| format!("Xvfb displayfd read failed: {err}"))?;
        if byte[0] == b'\n' {
            break;
        }
        buf.push(byte[0]);
    }
    let number = String::from_utf8(buf)
        .map_err(|err| format!("Xvfb displayfd was not UTF-8: {err}"))?
        .trim()
        .to_string();
    if number.is_empty() || !number.chars().all(|c| c.is_ascii_digit()) {
        return Err(format!(
            "Xvfb displayfd returned invalid display: {number:?}"
        ));
    }
    Ok(number)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use tokio::io::BufReader;

    #[tokio::test]
    async fn displayfd_reads_numeric_display() {
        let mut reader = BufReader::new(Cursor::new(b"99\ntrailing"));
        assert_eq!(read_displayfd(&mut reader).await.unwrap(), "99");
    }

    #[tokio::test]
    async fn displayfd_rejects_non_numeric() {
        let mut reader = BufReader::new(Cursor::new(b":99\n"));
        assert!(read_displayfd(&mut reader).await.is_err());
    }
}
