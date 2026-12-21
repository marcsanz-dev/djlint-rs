//! A language server for editors, over stdio: `--lsp`. Port of djLint's
//! `server.py`.
//!
//! It speaks the Language Server Protocol 3.17 without a library, because
//! what a server of a linter and a formatter needs of the protocol is small:
//! keep the open documents, report their findings, and format them.
//!
//! One thread reads messages as they come, so that a cancel can overtake the
//! request it cancels; [`Server`] handles them in order on the main thread.

mod document;
mod paths;
mod protocol;
mod settings;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::BufReader;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use self::document::{Document, edits};
use self::protocol::{object, text};
use self::settings::{is_path_setting, profile_of_language, setting_name};
use crate::config::Config;
use crate::python::{PyDict, PyValue};

const LOG_ERROR: i64 = 1;
const LOG_WARNING: i64 = 2;

const SYNC_FULL: i64 = 1;

/// How long typing has to pause before an open document is linted.
const DEBOUNCE: Duration = Duration::from_millis(200);
const CLIENT_TIMEOUT: Duration = Duration::from_secs(5);
/// Cancels of requests that have finished have nothing to clear them.
const MAX_CANCELLED: usize = 1000;
/// How long what is still queued gets once the client has said to exit or
/// left, since a lint that doesn't end must not keep the process around.
const EXIT_GRACE: Duration = Duration::from_secs(5);

const CONFIG_FILES: [&str; 7] = [
    "pyproject.toml",
    "djlint.toml",
    ".djlint.toml",
    ".djlintrc",
    ".djlint_rules.yaml",
    ".editorconfig",
    ".gitignore",
];

/// Run the server on stdio, until the client ends it; returns the exit code.
pub fn serve() -> u8 {
    let (inbox, messages) = channel();
    let link = Arc::new(Link::new(inbox));
    let reading = Arc::clone(&link);
    std::thread::spawn(move || {
        reading.read_messages();
        reading.queue(Event::Gone);
        reading.exit_soon();
    });
    Server::new(link).run(&messages)
}

/// Lock, whatever a thread that panicked left behind.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the main thread waits for.
enum Event {
    Message(PyDict),
    /// The settings arrived after the server had stopped waiting for them.
    LateAnswer,
    /// The client is gone.
    Gone,
}

#[derive(Clone)]
struct Answer {
    result: PyValue,
    failed: bool,
}

/// A request of the server that the client has yet to answer.
#[derive(Default)]
struct Pending {
    answer: Mutex<Option<Answer>>,
    answered: Condvar,
}

impl Pending {
    fn answer(&self) -> Option<Answer> {
        lock(&self.answer).clone()
    }

    fn set(&self, answer: Answer) {
        *lock(&self.answer) = Some(answer);
        self.answered.notify_all();
    }

    fn wait(&self, timeout: Duration) -> Option<Answer> {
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
enum Id {
    Number(i64),
    Text(String),
}

impl Id {
    fn of(value: &PyValue) -> Option<Id> {
        match value {
            PyValue::Int(n) => Some(Id::Number(*n)),
            PyValue::Str(s) => Some(Id::Text(s.clone())),
            _ => None,
        }
    }

    fn json(&self) -> PyValue {
        match self {
            Id::Number(n) => PyValue::Int(*n),
            Id::Text(s) => text(s),
        }
    }
}

/// The connection to the client, which both threads use.
struct Link {
    inbox: Sender<Event>,
    /// Held while a message is written, so that two never mix.
    writing: Mutex<()>,
    cancelled: Mutex<HashSet<Id>>,
    /// The requests of the server, and the id the last one took.
    pending: Mutex<(HashMap<i64, Arc<Pending>>, i64)>,
    /// The request for settings that took too long.
    unanswered: Mutex<Option<Arc<Pending>>>,
    shutdown_requested: AtomicBool,
}

impl Link {
    fn new(inbox: Sender<Event>) -> Link {
        Link {
            inbox,
            writing: Mutex::default(),
            cancelled: Mutex::default(),
            pending: Mutex::default(),
            unanswered: Mutex::default(),
            shutdown_requested: AtomicBool::new(false),
        }
    }

    fn queue(&self, event: Event) {
        // it fails only once the server has ended
        let _ = self.inbox.send(event);
    }

    /// End the process if the queued messages are not done in time.
    fn exit_soon(self: &Arc<Self>) {
        let link = Arc::clone(self);
        std::thread::spawn(move || {
            std::thread::sleep(EXIT_GRACE);
            let clean = link.shutdown_requested.load(Ordering::SeqCst);
            std::process::exit(if clean { 0 } else { 1 });
        });
    }

    fn read_messages(self: &Arc<Self>) {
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

    fn write(&self, message: PyValue) {
        let _writing = lock(&self.writing);
        if protocol::write_message(&mut std::io::stdout().lock(), message).is_err() {
            // The client is gone, with nobody left to tell.
            std::process::exit(1);
        }
    }

    fn notify(&self, method: &str, params: PyValue) {
        self.write(object([("method", text(method)), ("params", params)]));
    }

    fn respond_error(&self, id: PyValue, code: i64, message: &str) {
        let error = object([("code", PyValue::Int(code)), ("message", text(message))]);
        self.write(object([("id", id), ("error", error)]));
    }

    fn send_request(&self, method: &str, params: PyValue) -> Arc<Pending> {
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

    fn log(&self, level: i64, message: &str) {
        self.notify("window/logMessage", note(level, message));
    }
}

fn note(level: i64, message: &str) -> PyValue {
    object([("type", PyValue::Int(level)), ("message", text(message))])
}

/// A field that a message must have, as `params[key]` reads it.
fn field<'a>(params: &'a PyDict, key: &str) -> Result<&'a PyValue, String> {
    params
        .get(key)
        .ok_or_else(|| format!("{key} is missing from the message"))
}

fn dict_field<'a>(params: &'a PyDict, key: &str) -> Result<&'a PyDict, String> {
    field(params, key)?
        .as_dict()
        .ok_or_else(|| format!("{key} should be an object"))
}

fn list_field<'a>(params: &'a PyDict, key: &str) -> Result<&'a [PyValue], String> {
    match field(params, key)? {
        PyValue::List(items) => Ok(items),
        _ => Err(format!("{key} should be a list")),
    }
}

fn str_field<'a>(params: &'a PyDict, key: &str) -> Result<&'a str, String> {
    field(params, key)?
        .as_str()
        .ok_or_else(|| format!("{key} should be a string"))
}

fn int_field(params: &PyDict, key: &str) -> Result<i64, String> {
    match field(params, key)? {
        PyValue::Int(n) => Ok(*n),
        _ => Err(format!("{key} should be a whole number")),
    }
}

/// The document a message is about.
fn uri_of(params: &PyDict) -> Result<&str, String> {
    str_field(dict_field(params, "textDocument")?, "uri")
}

/// The folder of an entry of `workspaceFolders`.
fn folder_path(folder: &PyValue) -> Option<PathBuf> {
    paths::path_of_uri(folder.as_dict()?.get("uri")?.as_str()?)
}

/// What a panic said, or the exception that stopped the formatter.
fn panic_message(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<crate::format::Exception>()
        .map(|exception| exception.0.clone())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .or_else(|| panic.downcast_ref::<&str>().map(ToString::to_string))
        .unwrap_or_else(|| "unknown error".to_string())
}

struct Server {
    link: Arc<Link>,
    capabilities: PyDict,
    asks_settings: bool,
    initialized: bool,
    shutting_down: bool,
    exit_code: Option<u8>,
    folders: Vec<PathBuf>,
    documents: HashMap<String, Document>,
    /// The documents to lint at the next pause.
    stale: BTreeSet<String>,
    init_settings: PyDict,
    settings: HashMap<String, PyDict>,
    watching: Option<Arc<Pending>>,
    /// By folder, options and language.
    configs: HashMap<(PathBuf, String, String), Arc<Config>>,
    reported: HashSet<String>,
    /// Goes up with every change that can change a finding of an unchanged
    /// document, to tell a client that asks if it has the latest.
    generation: u64,
}

impl Server {
    fn new(link: Arc<Link>) -> Server {
        Server {
            link,
            capabilities: PyDict::new(),
            asks_settings: false,
            initialized: false,
            shutting_down: false,
            exit_code: None,
            folders: Vec::new(),
            documents: HashMap::new(),
            stale: BTreeSet::new(),
            init_settings: PyDict::new(),
            settings: HashMap::new(),
            watching: None,
            configs: HashMap::new(),
            reported: HashSet::new(),
            generation: 0,
        }
    }

    /// Answer the client until it tells the server to exit.
    fn run(&mut self, messages: &Receiver<Event>) -> u8 {
        loop {
            if let Some(code) = self.exit_code {
                return code;
            }
            let event = if self.stale.is_empty() {
                messages.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                messages.recv_timeout(DEBOUNCE)
            };
            match event {
                Ok(Event::Message(message)) => self.handle(&message),
                Ok(Event::LateAnswer) => self.take_late_settings(),
                Err(RecvTimeoutError::Timeout) => self.lint_stale(),
                Ok(Event::Gone) | Err(RecvTimeoutError::Disconnected) => {
                    return if self.shutting_down { 0 } else { 1 };
                }
            }
        }
    }

    /// Show a problem with a setup, which every run would run into.
    fn report_once(&mut self, message: String, level: i64) {
        self.link.log(level, &message);
        if !self.reported.contains(&message) {
            self.link
                .notify("window/showMessage", note(level, &message));
            self.reported.insert(message);
        }
    }

    /// Show what djLint says about the settings, as the command line would.
    fn warn(&mut self, message: &str) {
        self.report_once(format!("djLint: {message}"), LOG_WARNING);
    }

    fn handle(&mut self, message: &PyDict) {
        let id = message.get("id");
        let Some(method) = message.get("method").and_then(PyValue::as_str) else {
            if let Some(id) = id {
                let id = Id::of(id).map_or(PyValue::None, |id| id.json());
                self.link
                    .respond_error(id, protocol::INVALID_REQUEST, "Invalid method");
            }
            return;
        };
        let empty = PyDict::new();
        let params = message
            .get("params")
            .and_then(PyValue::as_dict)
            .unwrap_or(&empty);
        match id {
            Some(id) if method != "exit" => self.handle_request(id, method, params),
            _ => {
                if let Err(error) = self.handle_notification(method, params) {
                    self.link
                        .log(LOG_ERROR, &format!("Dropped a message: {error}"));
                }
            }
        }
    }

    fn handle_request(&mut self, id: &PyValue, method: &str, params: &PyDict) {
        let link = Arc::clone(&self.link);
        let Some(id) = Id::of(id) else {
            return link.respond_error(PyValue::None, protocol::INVALID_REQUEST, "Invalid id");
        };
        let fail = |code, message: &str| link.respond_error(id.json(), code, message);
        {
            let mut cancelled = lock(&link.cancelled);
            if cancelled.len() > MAX_CANCELLED {
                cancelled.clear();
            }
            if cancelled.remove(&id) {
                return fail(protocol::REQUEST_CANCELLED, "Request cancelled");
            }
        }
        if !self.initialized {
            if method != "initialize" {
                return fail(protocol::SERVER_NOT_INITIALIZED, "Not initialized");
            }
            let result = self.initialize(params);
            return link.write(object([("id", id.json()), ("result", result)]));
        }
        if self.shutting_down || method == "initialize" {
            return fail(protocol::INVALID_REQUEST, "Not at this point");
        }
        let result = match method {
            "shutdown" => {
                self.shutting_down = true;
                Ok(PyValue::None)
            }
            "textDocument/formatting" => self.format(params),
            "textDocument/diagnostic" => self.pull_diagnostics(params),
            _ => {
                return fail(
                    protocol::METHOD_NOT_FOUND,
                    &format!("Unknown method {method}"),
                );
            }
        };
        match result {
            Ok(result) => link.write(object([("id", id.json()), ("result", result)])),
            Err(error) => fail(protocol::REQUEST_FAILED, &error),
        }
    }

    fn handle_notification(&mut self, method: &str, params: &PyDict) -> Result<(), String> {
        if method == "exit" {
            self.exit_code = Some(if self.shutting_down { 0 } else { 1 });
            return Ok(());
        }
        if !self.initialized {
            return Ok(());
        }
        match method {
            "initialized" => self.watch_configuration(),
            "textDocument/didOpen" => self.did_open(dict_field(params, "textDocument")?)?,
            "textDocument/didChange" => self.did_change(params)?,
            "textDocument/didSave" => self.did_save(uri_of(params)?),
            "textDocument/didClose" => self.did_close(uri_of(params)?),
            "workspace/didChangeConfiguration" => {
                self.take_pushed_settings(params.get("settings"));
                self.settings.clear();
                self.asks_settings = self.workspace_capability(&["configuration"]);
                self.configuration_changed();
            }
            "workspace/didChangeWatchedFiles" => self.configuration_changed(),
            "workspace/didChangeWorkspaceFolders" => {
                self.did_change_folders(dict_field(params, "event")?)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn initialize(&mut self, params: &PyDict) -> PyValue {
        let dict = |key: &str| {
            params
                .get(key)
                .and_then(PyValue::as_dict)
                .cloned()
                .unwrap_or_default()
        };
        self.capabilities = dict("capabilities");
        self.init_settings = dict("initializationOptions");
        self.asks_settings = self.workspace_capability(&["configuration"]);
        if let Some(PyValue::List(folders)) = params.get("workspaceFolders") {
            self.folders = folders.iter().filter_map(folder_path).collect();
        }
        if self.folders.is_empty() {
            let root = params.get("rootUri").and_then(PyValue::as_str);
            self.folders.extend(root.and_then(paths::path_of_uri));
        }
        self.initialized = true;

        let yes = PyValue::Bool(true);
        let no = PyValue::Bool(false);
        let sync = object([
            ("openClose", yes.clone()),
            ("change", PyValue::Int(SYNC_FULL)),
            ("save", object([("includeText", no.clone())])),
        ]);
        let folders = object([
            ("supported", yes.clone()),
            ("changeNotifications", yes.clone()),
        ]);
        let mut offered = PyDict(vec![
            ("positionEncoding".to_string(), text("utf-16")),
            ("textDocumentSync".to_string(), sync),
            ("documentFormattingProvider".to_string(), yes),
            (
                "workspace".to_string(),
                object([("workspaceFolders", folders)]),
            ),
        ]);
        if self.pulls_diagnostics() {
            offered.insert(
                "diagnosticProvider".to_string(),
                object([
                    ("identifier", text("djlint")),
                    ("interFileDependencies", no.clone()),
                    ("workspaceDiagnostics", no),
                ]),
            );
        }
        let version = &crate::patterns::DATA_SET.djlint_version;
        object([
            ("capabilities", PyValue::Dict(offered)),
            (
                "serverInfo",
                object([("name", text("djLint")), ("version", text(version))]),
            ),
        ])
    }

    /// Whether the client asks for findings, rather than waits for them.
    fn pulls_diagnostics(&self) -> bool {
        self.capabilities
            .get("textDocument")
            .and_then(PyValue::as_dict)
            .is_some_and(|text_document| text_document.contains_key("diagnostic"))
    }

    fn workspace_capability(&self, keys: &[&str]) -> bool {
        let mut capability = self.capabilities.get("workspace");
        for key in keys {
            capability = capability
                .and_then(PyValue::as_dict)
                .and_then(|c| c.get(key));
        }
        capability.is_some_and(PyValue::truthy)
    }

    fn watch_configuration(&mut self) {
        let register = |registration: PyValue| {
            let registrations = PyValue::List(vec![registration]);
            self.link.send_request(
                "client/registerCapability",
                object([("registrations", registrations)]),
            )
        };
        if self.workspace_capability(&["didChangeConfiguration", "dynamicRegistration"]) {
            register(object([
                ("id", text("djlint-settings")),
                ("method", text("workspace/didChangeConfiguration")),
            ]));
        }
        if self.workspace_capability(&["didChangeWatchedFiles", "dynamicRegistration"]) {
            let watchers = CONFIG_FILES
                .iter()
                .map(|name| object([("globPattern", text(format!("**/{name}")))]))
                .collect();
            let watching = register(object([
                ("id", text("djlint-configuration")),
                ("method", text("workspace/didChangeWatchedFiles")),
                (
                    "registerOptions",
                    object([("watchers", PyValue::List(watchers))]),
                ),
            ]));
            self.watching = Some(watching);
        }
    }

    fn did_open(&mut self, document: &PyDict) -> Result<(), String> {
        let uri = str_field(document, "uri")?;
        let language = match document.get("languageId") {
            Some(_) => str_field(document, "languageId")?,
            None => "",
        };
        let opened = Document::new(
            str_field(document, "text")?.to_string(),
            language.to_string(),
            int_field(document, "version")?,
        );
        self.documents.insert(uri.to_string(), opened);
        self.stale.insert(uri.to_string());
        if self.reads_configuration_again() {
            self.forget_configuration();
        }
        Ok(())
    }

    fn did_save(&mut self, uri: &str) {
        if self.documents.contains_key(uri) {
            self.stale.insert(uri.to_string());
        }
        if self.reads_configuration_again() {
            self.forget_configuration();
            self.refresh_diagnostics();
        }
    }

    fn did_change(&mut self, params: &PyDict) -> Result<(), String> {
        let identifier = dict_field(params, "textDocument")?;
        let uri = str_field(identifier, "uri")?;
        let Some(document) = self.documents.get_mut(uri) else {
            return Ok(());
        };
        let changed = list_field(params, "contentChanges")?
            .last()
            .and_then(PyValue::as_dict)
            .ok_or("contentChanges is empty")?;
        *document = Document::new(
            str_field(changed, "text")?.to_string(),
            std::mem::take(&mut document.language),
            int_field(identifier, "version")?,
        );
        self.stale.insert(uri.to_string());
        Ok(())
    }

    fn did_close(&mut self, uri: &str) {
        self.documents.remove(uri);
        self.stale.remove(uri);
        self.settings.remove(uri);
        if !self.pulls_diagnostics() {
            let nothing = PyValue::List(Vec::new());
            self.link.notify(
                "textDocument/publishDiagnostics",
                object([("uri", text(uri)), ("diagnostics", nothing)]),
            );
        }
    }

    fn did_change_folders(&mut self, event: &PyDict) -> Result<(), String> {
        let removed: Vec<PathBuf> = list_field(event, "removed")?
            .iter()
            .filter_map(folder_path)
            .collect();
        let added = list_field(event, "added")?.iter().filter_map(folder_path);
        self.folders.retain(|folder| !removed.contains(folder));
        self.folders.extend(added);
        self.settings.clear();
        self.configuration_changed();
        Ok(())
    }

    /// Whether nothing would say that the configuration changed.
    fn reads_configuration_again(&self) -> bool {
        let watched = self
            .watching
            .as_ref()
            .and_then(|watching| watching.answer())
            .is_some_and(|answer| !answer.failed);
        !watched
            || self
                .settings
                .values()
                .flat_map(PyDict::keys)
                .any(|name| is_path_setting(&setting_name(name)))
    }

    fn forget_configuration(&mut self) {
        self.generation += 1;
        self.configs.clear();
    }

    fn configuration_changed(&mut self) {
        self.forget_configuration();
        self.reported.clear();
        self.refresh_diagnostics();
    }

    fn refresh_diagnostics(&mut self) {
        if !self.pulls_diagnostics() {
            self.stale.extend(self.documents.keys().cloned());
        } else if self.workspace_capability(&["diagnostics", "refreshSupport"]) {
            self.link
                .send_request("workspace/diagnostic/refresh", object([]));
        }
    }

    /// Ask again, if an editor that took too long has answered.
    fn take_late_settings(&mut self) {
        let mut unanswered = lock(&self.link.unanswered);
        if unanswered.as_ref().is_some_and(|p| p.answer().is_some()) {
            *unanswered = None;
            drop(unanswered);
            self.asks_settings = true;
            self.settings.clear();
            self.configuration_changed();
        }
    }

    /// Keep the settings of a push, which may be for other servers.
    fn take_pushed_settings(&mut self, pushed: Option<&PyValue>) {
        let Some(pushed) = pushed.and_then(PyValue::as_dict) else {
            return;
        };
        match pushed.get("djlint") {
            Some(section) => self.init_settings = section.as_dict().cloned().unwrap_or_default(),
            None if settings::names_a_setting(pushed) => self.init_settings = pushed.clone(),
            None => {}
        }
    }

    /// The settings of a document, which the client is asked for once.
    fn settings_for(&mut self, uri: &str) -> PyDict {
        self.take_late_settings();
        if let Some(settings) = self.settings.get(uri) {
            return settings.clone();
        }
        let mut settings = self.init_settings.clone();
        if self.asks_settings {
            let item = object([("scopeUri", text(uri)), ("section", text("djlint"))]);
            let pending = self.link.send_request(
                "workspace/configuration",
                object([("items", PyValue::List(vec![item]))]),
            );
            let Some(answer) = pending.wait(CLIENT_TIMEOUT) else {
                self.asks_settings = false;
                *lock(&self.link.unanswered) = Some(Arc::clone(&pending));
                if pending.answer().is_some() {
                    self.link.queue(Event::LateAnswer);
                }
                self.link.log(
                    LOG_WARNING,
                    "The editor didn't answer workspace/configuration.",
                );
                return settings;
            };
            if let PyValue::List(sections) = &answer.result
                && let Some(PyValue::Dict(section)) = sections.first()
            {
                settings = settings.merged(section);
            }
        }
        self.settings.insert(uri.to_string(), settings.clone());
        settings
    }

    /// The workspace folder of a document, the nearest one if they nest.
    fn folder_of(&self, document: Option<&Path>) -> PathBuf {
        document
            .and_then(|document| {
                self.folders
                    .iter()
                    .filter(|folder| paths::is_inside(document, folder))
                    .max_by_key(|folder| folder.components().count())
            })
            .or(self.folders.first())
            .cloned()
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_default())
    }

    /// Whether a run on the workspace folder would leave the file out.
    fn is_excluded(&self, config: &Config, path: &Path) -> bool {
        crate::discover::is_excluded_from(config, path, &self.folder_of(Some(path)))
    }

    /// The configuration of a document, with `indent` in place of the one it
    /// sets.
    fn config(&mut self, uri: &str, indent: Option<i64>) -> Result<Arc<Config>, String> {
        let path = paths::path_of_uri(uri);
        let settings = self.settings_for(uri);
        let root = self.folder_of(path.as_deref());
        let mut unknown = Vec::new();
        let options = settings::read_options(
            &settings,
            |value| root.join(paths::expand_user(value)),
            |warning| unknown.push(warning),
        );
        for warning in unknown {
            self.warn(&warning);
        }
        let mut options = options?;
        if indent.is_some() {
            options.indent = indent;
        }
        let folder = match &path {
            Some(path) => path.parent().unwrap_or(path).to_path_buf(),
            None => self.folder_of(None),
        };
        let language = self
            .documents
            .get(uri)
            .map(|document| document.language.clone())
            .unwrap_or_default();
        let key = (folder, format!("{options:?}"), language);
        if let Some(config) = self.configs.get(&key) {
            return Ok(Arc::clone(config));
        }

        // Only the configuration that ends up in use says what's wrong with
        // it: a rule left out under html can run under the document's profile.
        let source = key.0.to_string_lossy();
        let mut warnings = Vec::new();
        let mut load = |options: &crate::config::Options| {
            warnings.clear();
            Config::with_reporter(&source, options, &mut |w| warnings.push(w.to_string()))
                .map_err(|error| error.message)
        };
        let mut config = load(&options)?;
        if options.profile.is_none()
            && !config.has_profile
            && let Some(profile) = profile_of_language(&key.2)
        {
            options.profile = Some(profile.to_string());
            config = load(&options)?;
        }
        for warning in warnings {
            self.warn(&warning);
        }
        let config = Arc::new(config);
        self.configs.insert(key, Arc::clone(&config));
        Ok(config)
    }

    fn lint(&mut self, uri: &str) -> Result<Vec<PyValue>, String> {
        let config = self.config(uri, None)?;
        let path = paths::path_of_uri(uri);
        if let Some(path) = &path
            && self.is_excluded(&config, path)
        {
            return Ok(Vec::new());
        }
        let Some(document) = self.documents.get(uri) else {
            return Ok(Vec::new());
        };
        if is_turned_off(&config, &document.text) {
            return Ok(Vec::new());
        }
        let filename = path.map_or_else(
            || "-".to_string(),
            |path| path.to_string_lossy().replace('\\', "/"),
        );
        // As reading a file does, or a rule on blank lines misses `\r\n`.
        let html = document.text.replace("\r\n", "\n");
        let mut findings = catch_unwind(AssertUnwindSafe(|| {
            crate::engine::lint(&html, &filename, &config)
        }))
        .map_err(|panic| panic_message(&*panic))?;
        findings.sort_by_key(|finding| (finding.line.line, finding.line.column));
        Ok(findings
            .iter()
            .map(|finding| document.diagnostic(finding))
            .collect())
    }

    /// Lint, reporting what stops djLint instead of ending the server.
    fn safe_lint(&mut self, uri: &str) -> PyValue {
        PyValue::List(self.lint(uri).unwrap_or_else(|error| {
            self.report_once(format!("djLint failed: {error}"), LOG_ERROR);
            Vec::new()
        }))
    }

    fn lint_stale(&mut self) {
        let stale = std::mem::take(&mut self.stale);
        if self.pulls_diagnostics() {
            return;
        }
        for uri in stale {
            let Some(version) = self.documents.get(&uri).map(|document| document.version) else {
                continue;
            };
            let diagnostics = self.safe_lint(&uri);
            self.link.notify(
                "textDocument/publishDiagnostics",
                object([
                    ("uri", text(uri)),
                    ("version", PyValue::Int(version)),
                    ("diagnostics", diagnostics),
                ]),
            );
        }
    }

    fn pull_diagnostics(&mut self, params: &PyDict) -> Result<PyValue, String> {
        let uri = uri_of(params)?;
        if !self.documents.contains_key(uri) {
            let nothing = PyValue::List(Vec::new());
            return Ok(object([("kind", text("full")), ("items", nothing)]));
        }
        self.take_late_settings();
        let mut hasher = DefaultHasher::new();
        self.documents[uri].text.hash(&mut hasher);
        let result_id = text(format!("{}-{:016x}", self.generation, hasher.finish()));
        if params.get("previousResultId") == Some(&result_id) {
            return Ok(object([
                ("kind", text("unchanged")),
                ("resultId", result_id),
            ]));
        }
        let items = self.safe_lint(uri);
        Ok(object([
            ("kind", text("full")),
            ("resultId", result_id),
            ("items", items),
        ]))
    }

    fn format(&mut self, params: &PyDict) -> Result<PyValue, String> {
        let uri = uri_of(params)?;
        if !self.documents.contains_key(uri) {
            return Ok(PyValue::None);
        }
        let settings = self.settings_for(uri);
        let indent = if settings::uses_editor_indentation(&settings) {
            Some(int_field(dict_field(params, "options")?, "tabSize")?)
        } else {
            None
        };
        let config = self.config(uri, indent)?;
        let path = paths::path_of_uri(uri);
        let config = match &path {
            Some(path) if self.is_excluded(&config, path) => return Ok(PyValue::None),
            Some(path) => config.for_file(path),
            None => std::borrow::Cow::Borrowed(&*config),
        };
        let source = &self.documents[uri].text;
        if is_turned_off(&config, source) {
            return Ok(PyValue::List(Vec::new()));
        }
        let formatted = catch_unwind(AssertUnwindSafe(|| crate::format::format(&config, source)))
            .map_err(|panic| panic_message(&*panic))?;
        Ok(PyValue::List(edits(source, &formatted)))
    }
}

/// Whether `require_pragma` leaves the text out.
fn is_turned_off(config: &Config, text: &str) -> bool {
    let first_line = text.split('\n').next().unwrap_or("");
    config.require_pragma && !crate::discover::has_pragma(config, first_line)
}
