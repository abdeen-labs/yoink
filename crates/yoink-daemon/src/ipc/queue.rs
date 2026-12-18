// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The bounded outgoing queue of one client. A client that lets more than
//! [`MAX_PENDING_MESSAGES`] messages or [`MAX_PENDING_BYTES`] bytes pile up is dropped, so a slow
//! or stuck reader never makes the daemon hold more memory or wait.

use std::collections::VecDeque;
use std::sync::Arc;

/// Most messages pending for one client.
pub const MAX_PENDING_MESSAGES: usize = 256;
/// Most bytes pending for one client.
pub const MAX_PENDING_BYTES: usize = 1 << 20;

/// The queue would pass a limit: the client is too slow and must be dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Overflow;

/// Whole encoded lines waiting to be written, the front one possibly partly written.
#[derive(Debug, Default)]
pub struct OutQueue {
    q: VecDeque<Arc<[u8]>>,
    /// Bytes of all queued lines not yet written.
    bytes: usize,
    /// Bytes of the front line already written.
    offset: usize,
}

impl OutQueue {
    /// An empty queue.
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a line. A line is always accepted into an empty queue (one maximum-size message
    /// must get through); otherwise the queue may not hold more than the limits afterwards.
    pub fn push(&mut self, line: Arc<[u8]>) -> Result<(), Overflow> {
        if !self.q.is_empty()
            && (self.q.len() + 1 > MAX_PENDING_MESSAGES
                || self.bytes + line.len() > MAX_PENDING_BYTES)
        {
            return Err(Overflow);
        }
        self.bytes += line.len();
        self.q.push_back(line);
        Ok(())
    }

    /// The unwritten rest of the front line. Its address stays valid until [`consume`] or
    /// [`clear`] (the line is shared and never moves).
    ///
    /// [`consume`]: Self::consume
    /// [`clear`]: Self::clear
    pub fn front(&self) -> Option<&[u8]> {
        self.q.front().map(|l| &l[self.offset..])
    }

    /// Marks `n` bytes of the front line as written; drops the line when it is done.
    pub fn consume(&mut self, n: usize) {
        let Some(front) = self.q.front() else {
            return;
        };
        let n = n.min(front.len() - self.offset);
        self.offset += n;
        self.bytes -= n;
        if self.offset == front.len() {
            self.q.pop_front();
            self.offset = 0;
        }
    }

    /// True when nothing is pending.
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.q.is_empty()
    }

    /// Lines pending (the partly written one included).
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.q.len()
    }

    /// Bytes pending.
    #[cfg(test)]
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Drops everything.
    pub fn clear(&mut self) {
        self.q.clear();
        self.bytes = 0;
        self.offset = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(n: usize) -> Arc<[u8]> {
        vec![b'x'; n].into()
    }

    #[test]
    fn message_limit() {
        let mut q = OutQueue::new();
        for _ in 0..MAX_PENDING_MESSAGES {
            q.push(line(10)).unwrap();
        }
        assert_eq!(q.len(), 256);
        assert_eq!(q.push(line(1)), Err(Overflow));
        // Writing one out makes room for one more.
        q.consume(10);
        assert_eq!(q.len(), 255);
        q.push(line(1)).unwrap();
        assert_eq!(q.push(line(1)), Err(Overflow));
    }

    #[test]
    fn byte_limit() {
        let mut q = OutQueue::new();
        q.push(line(MAX_PENDING_BYTES - 100)).unwrap();
        q.push(line(100)).unwrap();
        assert_eq!(q.bytes(), MAX_PENDING_BYTES);
        assert_eq!(q.push(line(1)), Err(Overflow));
        // A single line larger than the limit still goes into an empty queue.
        let mut q = OutQueue::new();
        q.push(line(MAX_PENDING_BYTES + 1)).unwrap();
        assert_eq!(q.push(line(1)), Err(Overflow));
    }

    #[test]
    fn partial_writes() {
        let mut q = OutQueue::new();
        q.push(b"abc\n".as_slice().into()).unwrap();
        q.push(b"de\n".as_slice().into()).unwrap();
        assert_eq!(q.bytes(), 7);
        assert_eq!(q.front(), Some(&b"abc\n"[..]));
        q.consume(2);
        assert_eq!(q.front(), Some(&b"c\n"[..]));
        assert_eq!((q.len(), q.bytes()), (2, 5));
        q.consume(2);
        assert_eq!(q.front(), Some(&b"de\n"[..]));
        q.consume(100); // never past the front line
        assert!(q.is_empty());
        assert_eq!(q.bytes(), 0);
        assert_eq!(q.front(), None);
        q.consume(1); // harmless when empty
        q.push(line(3)).unwrap();
        q.clear();
        assert!(q.is_empty() && q.bytes() == 0);
    }
}
