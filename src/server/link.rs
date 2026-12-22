//! The connection to the client: reading messages as they come, writing
//! them whole, and matching answers with the requests of the server.

use std::collections::{HashMap, HashSet};
use std::io::BufReader;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use super::protocol::{self, object, text};
use crate::python::{PyDict, PyValue};

pub const LOG_ERROR: i64 = 1;
pub const LOG_WARNING: i64 = 2;

/// How long what is still queued gets once the client has said to exit or
/// left, since a lint that doesn't end must not keep the process around.
const EXIT_GRACE: Duration = Duration::from_secs(5);

/// Lock, whatever a thread that panicked left behind.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the main thread waits for.
pub enum Event {
    Message(PyDict),
    /// The settings arrived after the server had stopped waiting for them.
    LateAnswer,
    /// The client is gone.
    Gone,
}

#[derive(Clone)]
pub struct Answer {
    pub result: PyValue,
    pub failed: bool,
}

/// A request of the server that the client has yet to answer.
#[derive(Default)]
pub struct Pending {
    answer: Mutex<Option<Answer>>,
    answered: Condvar,
}

impl Pending {
    pub fn answer(&self) -> Option<Answer> {
        lock(&self.answer).clone()
    }

    fn set(&self, answer: Answer) {
        *lock(&self.answer) = Some(answer);
        self.answered.notify_all();
    }

    pub fn wait(&self, timeout: Duration) -> Option<Answer> {
        let waiting = self
            .answered
            .wait_timeout_while(lock(&self.answer), timeout, |answer| answer.is_none());
        match waiting {
            Ok((answer, _)) => answer.clone(),
            Err(poisoned) => poisoned.into_inner().0.clone(),
        }
    }
}

/// The id of a request, which only a number or a string can be.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Id {
    Number(i64),
    Text(String),
}

impl Id {
    pub fn of(value: &PyValue) -> Option<Id> {
        match value {
            PyValue::Int(n) => Some(Id::Number(*n)),
            PyValue::Str(s) => Some(Id::Text(s.clone())),
            _ => None,
        }
    }

    pub fn json(&self) -> PyValue {
        match self {
            Id::Number(n) => PyValue::Int(*n),
            Id::Text(s) => text(s),
        }
    }
}

/// The connection to the client, which both threads use.
pub struct Link {
    inbox: Sender<Event>,
    /// Where messages go, from the first one on. Held while one is written, so
    /// that two never mix.
    output: Mutex<Option<std::fs::File>>,
    /// The requests to answer with an error instead, once their turn comes.
    pub cancelled: Mutex<HashSet<Id>>,
    /// The requests of the server, and the id the last one took.
    pending: Mutex<(HashMap<i64, Arc<Pending>>, i64)>,
    /// The request for settings that took too long.
    pub unanswered: Mutex<Option<Arc<Pending>>>,
    shutdown_requested: AtomicBool,
}

impl Link {
    pub fn new(inbox: Sender<Event>) -> Link {
        Link {
            inbox,
            output: Mutex::default(),
            cancelled: Mutex::default(),
            pending: Mutex::default(),
            unanswered: Mutex::default(),
            shutdown_requested: AtomicBool::new(false),
        }
    }

    pub fn queue(&self, event: Event) {
        // it fails only once the server has ended
        let _ = self.inbox.send(event);
    }

    /// End the process if the queued messages are not done in time.
    pub fn exit_soon(self: &Arc<Self>) {
        let link = Arc::clone(self);
        std::thread::spawn(move || {
            std::thread::sleep(EXIT_GRACE);
            let clean = link.shutdown_requested.load(Ordering::SeqCst);
            std::process::exit(if clean { 0 } else { 1 });
        });
    }

    pub fn read_messages(self: &Arc<Self>) {
        let mut reader = BufReader::new(std::io::stdin());
        while let Some(body) = protocol::read_message(&mut reader) {
            let message = match crate::pyjson::loads_bytes(&body) {
                Ok(PyValue::Dict(message)) => message,
                Ok(_) => {
                    self.log(LOG_ERROR, "Dropped a message that isn't an object.");
                    continue;
                }
                Err(_) => {
                    self.log(LOG_ERROR, "Dropped a message that isn't JSON.");
                    self.respond_error(PyValue::None, protocol::PARSE_ERROR, "Parse error");
                    continue;
                }
            };
            let method = message.get("method");
            match method.and_then(PyValue::as_str) {
                Some("$/cancelRequest") => {
                    let params = message.get("params").and_then(PyValue::as_dict);
                    if let Some(id) = params.and_then(|p| p.get("id")).and_then(Id::of) {
                        lock(&self.cancelled).insert(id);
                    }
                    continue;
                }
                Some("exit") => self.exit_soon(),
                Some("shutdown") => self.shutdown_requested.store(true, Ordering::SeqCst),
                _ if method.is_none() => {
                    self.take_answer(&message);
                    continue;
                }
                _ => {}
            }
            self.queue(Event::Message(message));
        }
    }

    fn take_answer(&self, message: &PyDict) {
        let Some(PyValue::Int(id)) = message.get("id") else {
            return;
        };
        let Some(pending) = lock(&self.pending).0.remove(id) else {
            return;
        };
        pending.set(Answer {
            result: message.get("result").cloned().unwrap_or(PyValue::None),
            failed: message.contains_key("error"),
        });
        if lock(&self.unanswered)
            .as_ref()
            .is_some_and(|late| Arc::ptr_eq(late, &pending))
        {
            self.queue(Event::LateAnswer);
        }
    }

    pub fn write(&self, message: PyValue) {
        let mut output = lock(&self.output);
        let written = match output.as_mut() {
            Some(output) => protocol::write_message(output, message),
            None => protocol::output()
                .and_then(|file| protocol::write_message(output.insert(file), message)),
        };
        if written.is_err() {
            // The client is gone, with nobody left to tell.
            std::process::exit(1);
        }
    }

    pub fn notify(&self, method: &str, params: PyValue) {
        self.write(object([("method", text(method)), ("params", params)]));
    }

    pub fn respond_error(&self, id: PyValue, code: i64, message: &str) {
        let error = object([("code", PyValue::Int(code)), ("message", text(message))]);
        self.write(object([("id", id), ("error", error)]));
    }

    pub fn send_request(&self, method: &str, params: PyValue) -> Arc<Pending> {
        let pending = Arc::new(Pending::default());
        let id = {
            let mut requests = lock(&self.pending);
            requests.1 += 1;
            let id = requests.1;
            requests.0.insert(id, Arc::clone(&pending));
            id
        };
        self.write(object([
            ("id", PyValue::Int(id)),
            ("method", text(method)),
            ("params", params),
        ]));
        pending
    }

    pub fn log(&self, level: i64, message: &str) {
        self.notify("window/logMessage", note(level, message));
    }
}

pub fn note(level: i64, message: &str) -> PyValue {
    object([("type", PyValue::Int(level)), ("message", text(message))])
}
