//! One file transfer at a time. Only the main loop touches the terminal.
//! Both directions have bounded queues, and control frames are emitted whole.
mod download;
mod upload;
use crate::{
    editor::Editor,
    jobs::{Cancellation, Worker},
    transfer::{Message, Task},
};
use std::{
    collections::VecDeque,
    io::{self, Write},
    path::PathBuf,
    sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError},
    time::{Duration, Instant},
};

enum Event {
    Bytes(String),
    Note(String),
    End(String, Option<PathBuf>),
}
type Result<T> = io::Result<T>;
fn err(s: impl Into<String>) -> io::Error {
    io::Error::other(s.into())
}
struct Session {
    id: String,
    input: Receiver<Message>,
    output: SyncSender<Event>,
    buffer: String,
    stop: Cancellation,
    permitted: bool,
}
impl Session {
    fn check(&self) -> Result<()> {
        if self.stop.stopped() {
            Err(err("Transfer cancelled"))
        } else {
            Ok(())
        }
    }
    fn post(&self, event: Event) -> Result<()> {
        self.output
            .send(event)
            .map_err(|_| err("Transfer cancelled"))
    }
    fn note(&self, note: String) -> Result<()> {
        self.post(Event::Note(note))
    }
    fn packet(&self, kind: &'static str) -> Message {
        Message::new(kind, &self.id)
    }
    fn send(&mut self, msg: Message) -> Result<()> {
        self.check()?;
        let wire = msg.wire();
        if wire.len() > 65536 {
            return Err(err("Transfer message too large"));
        }
        if self.buffer.len() + wire.len() > 60 * 1024 {
            self.flush()?
        }
        self.buffer.push_str(&wire);
        Ok(())
    }
    fn flush(&mut self) -> Result<()> {
        if self.buffer.is_empty() {
            return Ok(());
        }
        let data = std::mem::take(&mut self.buffer);
        self.post(Event::Bytes(data))
    }
    fn read(&mut self) -> Result<Message> {
        self.flush()?;
        let deadline = Instant::now() + Duration::from_secs(if self.permitted { 30 } else { 90 });
        loop {
            self.check()?;
            match self.input.recv_timeout(Duration::from_millis(40)) {
                Ok(m) if m.action == "cancel" || m.action == "status" && m.code() == "CANCELED" => {
                    return Err(err("Transfer cancelled"));
                }
                Ok(m) if m.rsync => return Err(err("Requested an unsupported transfer method")),
                Ok(m) => return Ok(m),
                Err(RecvTimeoutError::Disconnected) => return Err(err("Transfer cancelled")),
                _ if Instant::now() >= deadline => return Err(err("Transfer timed out")),
                _ => {}
            }
        }
    }
    fn status(&mut self, fid: &str) -> Result<Message> {
        for _ in 0..4096 {
            let m = self.read()?;
            if m.action == "status" && m.file == fid {
                return Ok(m);
            }
        }
        Err(err("Unexpected transfer response"))
    }
    fn confirm(&mut self) -> Result<()> {
        let m = self.status("")?;
        if m.code() != "OK" {
            return Err(err("File transfer refused by terminal"));
        }
        self.permitted = true;
        Ok(())
    }
    fn run(&mut self, task: Task) {
        let (result, refresh) = match task {
            Task::Download(paths, dest) => (self.download(&paths, &dest), None),
            Task::Upload(names, here) => (self.upload(&names, &here), Some(here)),
        };
        let msg = match result {
            Ok(msg) if !self.stop.stopped() => {
                let _ = self.send(self.packet("finish")).and_then(|()| self.flush());
                msg
            }
            failure => {
                self.buffer.clear();
                let cancelled = self.stop.stopped();
                if self.permitted || cancelled {
                    let _ = self.post(Event::Bytes(self.packet("cancel").wire()));
                }
                match failure {
                    Err(error) if !cancelled => error.to_string(),
                    _ => "Transfer cancelled".into(),
                }
            }
        };
        let _ = self.post(Event::End(msg, refresh));
    }
}
#[derive(Default)]
pub(super) struct Driver {
    id: String,
    worker: Worker<Event>,
    input: Option<SyncSender<Message>>,
    pending: VecDeque<Message>,
    more: bool,
    cancelled: bool,
    sent_cancel: bool,
}
impl Driver {
    pub fn start(&mut self, e: &mut Editor, task: Task) {
        if !e.caps.transfer() || self.input.is_some() {
            return;
        }
        let Ok(id) = crate::platform::control::random(12) else {
            e.status = "Cannot create a transfer session".into();
            return;
        };
        let (sender, input) = mpsc::sync_channel(64);
        self.input = Some(sender);
        self.id = id.clone();
        self.sent_cancel = false;
        self.cancelled = false;
        e.transfer.stopping = false;
        self.more = true;
        e.transfer.active = Some(matches!(task, Task::Upload(..)));
        e.status = "Waiting for the terminal to accept the transfer…".into();
        self.worker.start(move |stop, output| {
            Session {
                id,
                input,
                output,
                buffer: String::new(),
                stop,
                permitted: false,
            }
            .run(task)
        });
    }
    pub fn reply(&mut self, s: &str) {
        if self.input.is_none() || self.cancelled {
            return;
        }
        let Some(s) = s.strip_prefix("]5113;") else {
            return;
        };
        let Some(payload) = s.strip_suffix('\x07').or_else(|| s.strip_suffix("\x1b\\")) else {
            return;
        };
        let Some(m) = Message::parse(payload) else {
            self.cancel();
            return;
        };
        if m.id != self.id {
            return;
        }
        if self.pending.len() >= 1024 {
            self.cancel();
            return;
        }
        self.pending.push_back(m);
        self.drain()
    }
    fn drain(&mut self) {
        let Some(sender) = &self.input else { return };
        while let Some(msg) = self.pending.pop_front() {
            if let Err(TrySendError::Full(msg)) = sender.try_send(msg) {
                self.pending.push_front(msg);
                break;
            }
        }
    }
    pub fn busy(&self) -> bool {
        self.input.is_some()
    }
    pub fn backpressure(&self) -> bool {
        self.pending.len() >= 32
    }
    pub fn fast(&self) -> bool {
        self.more || !self.pending.is_empty()
    }
    pub fn cancel(&mut self) {
        self.worker.request_stop();
        self.pending.clear();
        self.cancelled = true
    }
    pub fn pump(&mut self, e: &mut Editor, out: &mut impl Write) -> Result<bool> {
        if !self.busy() {
            return Ok(false);
        }
        let mut changed = false;
        self.more = false;
        self.drain();
        for _ in 0..16 {
            let Some(event) = self.worker.receive() else {
                if !self.worker.running() {
                    self.shutdown(out);
                    e.transfer.active = None;
                    e.transfer.stopping = false;
                    e.status = "Transfer stopped".into();
                    self.input = None;
                    return Ok(true);
                }
                break;
            };
            match event {
                Event::Bytes(s) => {
                    let cancel = s.starts_with("\x1b]5113;ac=cancel;");
                    if !self.cancelled || cancel {
                        out.write_all(s.as_bytes())?;
                        out.flush()?;
                        self.sent_cancel |= cancel;
                        self.more = true;
                        break;
                    }
                }
                Event::Note(s) => {
                    e.status = s;
                    changed = true
                }
                Event::End(msg, refresh) => {
                    self.input = None;
                    self.pending.clear();
                    self.worker.cancel();
                    e.transfer.active = None;
                    e.transfer.stopping = false;
                    if let Some(dir) = refresh {
                        if e.doc().folder.as_ref().is_some_and(|f| f.dir == dir) {
                            super::folder::open(e, dir, crate::folder::Visit::Refresh)
                        } else if e.explorer.panel.is_some() {
                            super::list(e, crate::browser::Target::Explorer, dir, false)
                        }
                    }
                    e.notify(msg.as_str());
                    e.status = msg;
                    changed = true;
                    break;
                }
            }
        }
        Ok(changed)
    }
    pub fn shutdown(&mut self, out: &mut impl Write) {
        if self.busy() && !self.sent_cancel {
            let _ = out.write_all(Message::new("cancel", &self.id).wire().as_bytes());
            let _ = out.flush();
            self.sent_cancel = true;
        }
        self.worker.cancel();
        self.input = None
    }
}

#[cfg(test)]
#[path = "../../../tests/original/xfer_engine.rs"]
pub(crate) mod original_xfer_engine;
