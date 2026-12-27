use futures_lite::{AsyncRead, AsyncWrite};
use std::{
    fs::File,
    io::{self, Read, Seek, Write},
    path::Path,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, ready},
};

#[derive(Clone, Default)]
pub(crate) struct Traffic(Option<Arc<Mutex<File>>>);

fn read(file: &mut File) -> io::Result<u64> {
    let mut bytes = [0; 8];
    match file.metadata()?.len() {
        0 => return Ok(0),
        8 => {
            file.rewind()?;
            file.read_exact(&mut bytes)?;
        }
        _ => return Err(io::ErrorKind::InvalidData.into()),
    }
    Ok(u64::from_le_bytes(bytes))
}

impl Traffic {
    pub fn saved(path: &Path) -> io::Result<u64> {
        let mut file = match File::open(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
            result => result?,
        };
        file.lock_shared()?;
        read(&mut file)
    }

    pub fn open(path: &Path) -> io::Result<Self> {
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        Ok(Self(Some(Arc::new(Mutex::new(file)))))
    }

    // A CLI reset does not connect to the daemon. Lock the entire read/modify/write
    // so an active collector can never restore a pre-reset total.
    fn locked<T>(&self, action: impl FnOnce(&mut File) -> io::Result<T>) -> io::Result<T> {
        let state = self
            .0
            .as_ref()
            .ok_or_else(|| io::Error::other("Network usage unavailable."))?;
        let mut file = state.lock().unwrap();
        file.lock()?;
        let result = action(&mut file);
        file.unlock()?;
        result
    }

    pub fn bytes(&self) -> Option<u64> {
        self.locked(read).ok()
    }

    fn update(&self, change: impl FnOnce(u64) -> u64) -> io::Result<()> {
        self.locked(|file| {
            let bytes = change(read(file)?);
            file.rewind()?;
            file.write_all(&bytes.to_le_bytes())
        })
    }

    pub fn reset(&self) -> io::Result<()> {
        self.update(|_| 0)
    }

    pub(super) fn add(&self, count: usize) {
        if count > 0
            && self.0.is_some()
            && let Err(error) = self.update(|bytes| bytes.saturating_add(count as u64))
        {
            eprintln!("Cannot save network usage: {error}");
        }
    }

    pub(super) fn meter<T>(&self, stream: T) -> Metered<T> {
        Metered {
            stream,
            traffic: self.clone(),
        }
    }
}

pub(crate) struct Metered<T> {
    stream: T,
    pub(super) traffic: Traffic,
}

impl<T: AsyncRead + Unpin> AsyncRead for Metered<T> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        let n = ready!(Pin::new(&mut self.stream).poll_read(cx, buf))?;
        self.traffic.add(n);
        Poll::Ready(Ok(n))
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for Metered<T> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let n = ready!(Pin::new(&mut self.stream).poll_write(cx, buf))?;
        self.traffic.add(n);
        Poll::Ready(Ok(n))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_close(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_close(cx)
    }
}
