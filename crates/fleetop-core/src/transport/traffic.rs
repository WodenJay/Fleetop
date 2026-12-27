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
pub(crate) struct Traffic(Option<Arc<Mutex<Counter>>>);

struct Counter {
    file: File,
    bytes: u64,
}

impl Counter {
    // Keep one fixed-width record in the OS file cache. A reader can see the
    // latest total without an IPC connection, even after an abrupt process exit.
    fn store(&mut self, bytes: u64) -> io::Result<()> {
        self.file.rewind()?;
        self.file.lock()?;
        let result = self.file.write_all(&bytes.to_le_bytes());
        self.file.unlock()?;
        result
    }
}

impl Traffic {
    pub fn saved(path: &Path) -> io::Result<u64> {
        let mut file = match File::open(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
            result => result?,
        };
        file.lock_shared()?;
        let mut bytes = [0; 8];
        match file.metadata()?.len() {
            0 => return Ok(0),
            8 => file.read_exact(&mut bytes)?,
            _ => return Err(io::ErrorKind::InvalidData.into()),
        }
        Ok(u64::from_le_bytes(bytes))
    }

    pub fn open(path: &Path) -> io::Result<Self> {
        let bytes = Self::saved(path)?;
        let file = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        Ok(Self(Some(Arc::new(Mutex::new(Counter { file, bytes })))))
    }

    pub fn bytes(&self) -> Option<u64> {
        self.0.as_ref().map(|state| state.lock().unwrap().bytes)
    }

    pub fn reset(&self) -> io::Result<()> {
        let state = self
            .0
            .as_ref()
            .ok_or_else(|| io::Error::other("Network usage unavailable."))?;
        let mut counter = state.lock().unwrap();
        counter.store(0)?;
        counter.bytes = 0;
        Ok(())
    }

    pub(super) fn add(&self, count: usize) {
        if count > 0
            && let Some(state) = &self.0
        {
            let mut counter = state.lock().unwrap();
            let bytes = counter.bytes.saturating_add(count as u64);
            counter.bytes = bytes;
            if let Err(error) = counter.store(bytes) {
                eprintln!("Cannot save network usage: {error}");
            }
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
