//! Notices when the agent's program disconnects.

use std::{
    io,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll, ready},
};

use tokio::{
    io::{AsyncRead, ReadBuf},
    sync::Notify,
};

/// Input from the agent's program that gives a signal when it ends. rmcp only reports that the program
/// has disconnected after it has waited up to five seconds for running calls. By then, the program may
/// have killed the server.
pub struct Watched<R> {
    input: R,
    ended: Arc<Notify>,
}

impl<R> Watched<R> {
    /// Reads from `input`, and notifies `ended` when the input ends.
    pub fn new(input: R, ended: Arc<Notify>) -> Self {
        Self { input, ended }
    }
}

impl<R: AsyncRead + Unpin> AsyncRead for Watched<R> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let (before, had_room) = (buffer.filled().len(), buffer.remaining() > 0);
        let read = ready!(Pin::new(&mut self.input).poll_read(context, buffer));
        if read.is_err() || (had_room && buffer.filled().len() == before) {
            self.ended.notify_one();
        }
        Poll::Ready(read)
    }
}
