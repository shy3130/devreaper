use crate::i18n::tr;
use crate::scanner::ports::{Listener, list};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct PortList {
    pub cursor: usize,
    pub query: String,
    pub data: Option<Result<Vec<Listener>, String>>,
    pending: Option<JoinHandle<Result<Vec<Listener>, String>>>,
    last: Option<Instant>,
}

impl PortList {
    pub fn request_refresh(&mut self) {
        self.last = None;
    }

    // Called only while the tab is open. Never wait for a socket table read
    // on the input thread or enqueue more work behind a slow read.
    pub fn poll(&mut self) {
        if let Some(job) = &self.pending {
            if !job.is_finished() {
                return;
            }
            let selected = self.selected().map(|row| (row.port, row.pid));
            self.data =
                Some(self.pending.take().unwrap().join().unwrap_or_else(|_| {
                    Err(tr("读取端口失败", "Failed to read listeners").into())
                }));
            let index = self
                .visible()
                .position(|row| Some((row.port, row.pid)) == selected);
            self.cursor = index.unwrap_or(0);
            self.last = Some(Instant::now());
        } else if self
            .last
            .is_none_or(|at| at.elapsed() >= Duration::from_secs(3))
        {
            self.pending = Some(thread::spawn(list));
        }
    }

    pub fn visible(&self) -> impl Iterator<Item = &Listener> {
        let query = self.query.trim().to_lowercase();
        self.data
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .into_iter()
            .flatten()
            .filter(move |row| {
                query.is_empty()
                    || row.endpoints().contains(&query)
                    || row.pid.is_some_and(|pid| pid.to_string().contains(&query))
                    || row
                        .process
                        .as_ref()
                        .is_some_and(|name| name.to_lowercase().contains(&query))
                    || row
                        .cwd
                        .as_ref()
                        .is_some_and(|cwd| cwd.to_lowercase().contains(&query))
            })
    }

    pub fn selected(&self) -> Option<&Listener> {
        self.visible().nth(self.cursor)
    }
}
