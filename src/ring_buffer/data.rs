//! The bytes of one captured packet: in memory, or still in a recording's
//! spool file, so a long recording never has to fit in memory.

use std::borrow::Cow;
use std::fs::File;
use std::os::windows::fs::FileExt;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub enum PacketData {
    Memory(Arc<[u8]>),
    File { file: Arc<File>, offset: u64, len: u32 },
}

impl PacketData {
    pub fn len(&self) -> usize {
        match self {
            Self::Memory(b) => b.len(),
            Self::File { len, .. } => *len as usize,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn read(&self) -> Result<Cow<'_, [u8]>, String> {
        match self {
            Self::Memory(b) => Ok(Cow::Borrowed(b)),
            Self::File { file, offset, len } => {
                let mut buf = vec![0_u8; *len as usize];
                let mut at = 0;
                while at < buf.len() {
                    match file.seek_read(&mut buf[at..], offset + at as u64) {
                        Ok(0) => return Err("recording file is cut off".to_owned()),
                        Ok(n) => at += n,
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(e) => return Err(format!("read recording: {e}")),
                    }
                }
                Ok(Cow::Owned(buf))
            }
        }
    }
}

impl From<Vec<u8>> for PacketData {
    fn from(b: Vec<u8>) -> Self {
        Self::Memory(b.into())
    }
}

impl From<Arc<[u8]>> for PacketData {
    fn from(b: Arc<[u8]>) -> Self {
        Self::Memory(b)
    }
}

impl From<&[u8]> for PacketData {
    fn from(b: &[u8]) -> Self {
        Self::Memory(b.into())
    }
}
