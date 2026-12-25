use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AlertSound {
    Chime,
    Glass,
    #[default]
    #[serde(other)]
    Marimba,
}

pub fn play(sound: AlertSound) {
    let wav: &'static [u8] = match sound {
        AlertSound::Chime => include_bytes!("chime.wav"),
        AlertSound::Marimba => include_bytes!("marimba.wav"),
        AlertSound::Glass => include_bytes!("glass.wav"),
    };
    playback(Some(wav));
}

pub fn stop_preview() {
    playback(None);
}

#[cfg(windows)]
fn playback(wav: Option<&'static [u8]>) {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};

    // SAFETY: SND_MEMORY reads embedded WAV bytes with static lifetime, even during
    // asynchronous playback. A null pointer with no flags stops the sound.
    unsafe {
        PlaySoundW(
            wav.map_or(null(), |bytes| bytes.as_ptr().cast()),
            null_mut(),
            if wav.is_some() {
                SND_MEMORY | SND_ASYNC | SND_NODEFAULT
            } else {
                0
            },
        );
    }
}

#[cfg(unix)]
fn playback(wav: Option<&'static [u8]>) {
    use std::io::Write;
    use std::process::Command;
    use std::sync::{OnceLock, mpsc};
    use std::time::Duration;

    #[cfg(target_os = "macos")]
    const PLAYERS: &[&str] = &["afplay"];
    #[cfg(not(target_os = "macos"))]
    const PLAYERS: &[&str] = &["paplay", "aplay"];

    type Request = Option<&'static [u8]>;
    static TX: OnceLock<mpsc::Sender<Request>> = OnceLock::new();
    let tx = TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Request>();
        std::thread::spawn(move || {
            let mut pending = None;
            while let Some(request) = pending.take().or_else(|| rx.recv().ok()) {
                if let Some(bytes) = request {
                    let _ = play_file(bytes, &rx, &mut pending);
                }
            }
        });
        tx
    });
    let _ = tx.send(wav);

    fn play_file(
        bytes: &[u8],
        rx: &mpsc::Receiver<Request>,
        pending: &mut Option<Request>,
    ) -> std::io::Result<()> {
        let mut file = tempfile::Builder::new().suffix(".wav").tempfile()?;
        file.write_all(bytes)?;
        for player in PLAYERS {
            let Ok(mut child) = Command::new(player).arg(file.path()).spawn() else {
                continue;
            };
            loop {
                match child.try_wait() {
                    Ok(Some(status)) if status.success() => return Ok(()),
                    Ok(Some(_)) => break,
                    Ok(None) => match rx.recv_timeout(Duration::from_millis(15)) {
                        Err(mpsc::RecvTimeoutError::Timeout) => continue,
                        Ok(request) => *pending = Some(request),
                        Err(mpsc::RecvTimeoutError::Disconnected) => {}
                    },
                    Err(_) => {}
                }
                let _ = child.kill();
                child.wait()?;
                return Ok(());
            }
        }
        Ok(())
    }
}
