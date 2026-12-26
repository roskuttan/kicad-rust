//! Work on a thread of its own that goes on step by step. The window sends what the user does and
//! shows what comes back, so a step that takes long never holds up a frame.

use crate::app::Wake;
use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

pub(crate) enum News<N, D> {
    /// How things are after so many things that were asked for.
    Now(N, usize),
    /// What to change on the board, after so many things. The thread ends with this, as it needs
    /// the new board.
    Done(D, usize),
}

/// The thread, seen from the window. It ends when this goes away.
pub(crate) struct Lane<A, N, D> {
    asks: Sender<A>,
    news: Receiver<News<N, D>>,
    /// What it has not done yet, as far as it has said so.
    waiting: VecDeque<A>,
    /// How many things it has done.
    done: usize,
}

impl<A: Clone + Send + 'static, N: Send + 'static, D: Send + 'static> Lane<A, N, D> {
    /// `work` gets what is asked for, and a way to tell how things are after so many of them. That
    /// gives `false` once nobody listens any more.
    pub fn new(
        wake: Wake,
        work: impl FnOnce(&Receiver<A>, &mut dyn FnMut(N, usize) -> bool) -> Option<(D, usize)>
        + Send
        + 'static,
    ) -> Lane<A, N, D> {
        let (asks, asked) = channel();
        let (send, news) = channel();
        std::thread::spawn(move || {
            let tell = |n: News<N, D>| {
                let heard = send.send(n).is_ok();
                wake();
                heard
            };
            let end = work(&asked, &mut |now, count| tell(News::Now(now, count)));
            if let Some((changes, count)) = end {
                tell(News::Done(changes, count));
            }
        });
        Lane { asks, news, waiting: VecDeque::new(), done: 0 }
    }

    pub fn ask(&mut self, ask: A) {
        self.waiting.push_back(ask.clone());
        // Once it has ended, what waits is for the next one.
        let _ = self.asks.send(ask);
    }

    /// What it has not done yet, in order.
    pub fn waiting(&self) -> &VecDeque<A> {
        &self.waiting
    }

    /// What it has found out, if there is something new by then.
    pub fn hear(&mut self, until: Instant) -> Result<News<N, D>, RecvTimeoutError> {
        let left = match self.waiting.is_empty() {
            true => Duration::ZERO,
            false => until.saturating_duration_since(Instant::now()),
        };
        let news = self.news.recv_timeout(left)?;
        let (News::Done(_, count) | News::Now(_, count)) = &news;
        self.waiting.drain(..count - self.done);
        self.done = *count;
        Ok(news)
    }
}
