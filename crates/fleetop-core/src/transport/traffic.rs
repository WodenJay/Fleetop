use crate::{settings::Organization, stats};
use futures_lite::{AsyncRead, AsyncWrite};
use std::{
    io,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, ready},
};

#[derive(Clone, Default)]
pub(crate) struct Traffic {
    db: Option<Arc<Mutex<stats::Store>>>,
    organization: Arc<Mutex<Organization>>,
    alias: String,
}

impl Traffic {
    #[cfg(test)]
    pub(crate) fn test(path: &std::path::Path) -> Self {
        Self {
            db: Some(Arc::new(Mutex::new(stats::Store::open(path).unwrap()))),
            alias: "lab".into(),
            ..Default::default()
        }
    }
    pub fn start(organization: &Organization) -> Self {
        let mut meter = Self::default();
        meter.configure(organization);
        match stats::open() {
            Ok(db) => meter.db = Some(Arc::new(Mutex::new(db))),
            Err(e) => eprintln!("Cannot open statistics: {e}"),
        }
        meter
    }
    pub fn configure(&self, organization: &Organization) {
        self.organization.lock().unwrap().clone_from(organization);
    }
    pub fn server(&self, alias: &str) -> Self {
        Self {
            alias: alias.into(),
            ..self.clone()
        }
    }
    fn account(&self, up: usize, down: usize, lost: u32) {
        if let Some(db) = &self.db {
            let layout = self.organization.lock().unwrap();
            if let Err(e) = db.lock().unwrap().traffic(
                &self.alias,
                layout.original_group(&self.alias),
                stats::now(),
                up,
                down,
                lost,
            ) {
                eprintln!("Cannot save monitoring traffic: {e}");
            }
        }
    }
    pub fn disconnected(&self) {
        self.account(0, 0, 1);
    }
    pub(super) fn upload(&self, count: usize) {
        if count > 0 {
            self.account(count, 0, 0)
        }
    }
    pub fn batch(&self) -> stats::Batch {
        self.db
            .as_ref()
            .and_then(|db| db.lock().unwrap().batch().ok())
            .unwrap_or_default()
    }
    pub fn truncated(&self, group: &str, gap: stats::Range) {
        if let Some(db) = &self.db
            && let Err(e) = db.lock().unwrap().truncated(&self.alias, group, gap)
        {
            eprintln!("Cannot save history gap: {e}");
        }
    }
    pub fn record(&self, batch: &stats::Batch) {
        if let Some(db) = &self.db
            && let Err(e) = db.lock().unwrap().write(batch)
        {
            eprintln!("Cannot save statistics: {e}");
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
        if n > 0 {
            self.traffic.account(0, n, 0);
        }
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
        self.traffic.upload(n);
        Poll::Ready(Ok(n))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_close(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_close(cx)
    }
}
