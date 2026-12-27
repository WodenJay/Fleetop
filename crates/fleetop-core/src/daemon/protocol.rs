use super::{Client, Info, Request, receive, send};
use serde::{Deserialize, Serialize};
use std::{fmt, io};

// Bump only for incompatible monitoring or settings changes. Info and
// component-scoped update requests must remain usable across this boundary.
// Protocol 1 clients mistake disabled monitoring for an empty inventory.
// Protocol 2 residents do not record statistics or understand SyncStats.
const PROTOCOL: u32 = 3;

#[derive(Serialize)]
pub(super) struct Hello {
    protocol: u32,
    #[serde(flatten)]
    info: Info,
}

pub(super) fn hello(info: Info) -> Hello {
    Hello {
        protocol: PROTOCOL,
        info,
    }
}

#[derive(Debug, Deserialize)]
struct Peer {
    version: String,
    #[serde(default)]
    protocol: u32,
}

impl fmt::Display for Peer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Fleetop {} is incompatible with daemon {}.",
            crate::VERSION,
            self.version
        )
    }
}
impl std::error::Error for Peer {}

pub fn incompatible(error: &io::Error) -> Option<&str> {
    Some(&error.get_ref()?.downcast_ref::<Peer>()?.version)
}

impl Client {
    pub(super) fn negotiate(mut self) -> io::Result<Self> {
        send(&mut self.conn, Request::Info)?;
        let peer: Peer = receive(&mut self.conn)?;
        #[cfg(debug_assertions)]
        let peer = if std::env::var_os("FLEETOP_TEST_OLD_CLIENT").is_some()
            && let Some(root) = super::home()
            && let Ok(version) = std::fs::read_to_string(root.join("incompatible"))
        {
            Peer {
                version: version.trim().to_owned(),
                protocol: PROTOCOL + 1,
            }
        } else {
            peer
        };
        if peer.protocol != PROTOCOL {
            return Err(io::Error::new(io::ErrorKind::Unsupported, peer));
        }
        Ok(self)
    }
}
