use crate::chunks::{Chunks, Piece};
use crate::line::{self, Line};
use crate::lost_reads;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use wasm_bindgen::JsCast;
use web_time::{Duration, Instant};

const CHUNK: u64 = 1 << 20;
const CACHE_LIMIT: usize = 192 << 20;
const READAHEAD: u64 = 8;
const DIRECT: u64 = 16 << 20;

#[derive(Clone)]
enum Entry {
    Local(web_sys::File),
    Remote(Remote),
}

#[derive(Clone)]
struct Remote {
    url: Rc<str>,
    size: u64,
}

thread_local! {
    static OPENED: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
    static STALE: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
    static FILES: RefCell<BTreeMap<String, Entry>> = const { RefCell::new(BTreeMap::new()) };
    static CHUNKS: RefCell<Chunks> = RefCell::new(Chunks::new(CACHE_LIMIT));
    static LAST: RefCell<HashMap<Rc<str>, u64>> = RefCell::new(HashMap::new());
    static STATS: Cell<(u64, u64, f64)> = const { Cell::new((0, 0, 0.0)) };
    static DEFERRED: Cell<bool> = const { Cell::new(false) };
    static BLOCKED: Cell<bool> = const { Cell::new(false) };
    static WANTED: RefCell<Vec<(Origin, u64)>> = const { RefCell::new(Vec::new()) };
    static PENDING: RefCell<HashSet<Piece>> = RefCell::new(HashSet::new());
    /// The pieces that asking again won't bring, and why.
    static BROKEN: RefCell<HashMap<Piece, Broken>> = RefCell::new(HashMap::new());
    /// Files that a read which holds up everything else has given up. The next such read of them asks only once.
    static REFUSED: RefCell<HashSet<Rc<str>>> = RefCell::new(HashSet::new());
    /// Downloads that the server keeps refusing at this moment, and who hears when that begins and ends.
    static REFUSING: Cell<u32> = const { Cell::new(0) };
    static REFUSAL_REPORT: RefCell<Option<js_sys::Function>> = const { RefCell::new(None) };
    static LINE: RefCell<Line> = const { RefCell::new(Line::new()) };
    static MISSING: RefCell<Vec<Piece>> = const { RefCell::new(Vec::new()) };
    static TROUBLE: RefCell<line::Trouble> = RefCell::default();
    /// How long a read that holds up everything else waits for a lost connection. `None` means until it is back.
    static PATIENCE: Cell<Option<Duration>> = const { Cell::new(Some(DRAWING_PATIENCE)) };
}

/// How long a piece counts as refused before somebody may ask for it again.
const REFUSED_PAUSE: Duration = Duration::from_secs(10);

#[derive(Clone)]
enum Broken {
    Final(String),
    /// The server has it but won't send it. Somebody may ask again from then on.
    Refused(Instant),
}

/// From now on `report` is called with `true` when the server keeps refusing a file, and with `false` once it no longer does.
pub fn report_refusals(report: js_sys::Function) {
    REFUSAL_REPORT.set(Some(report));
}

fn tell_refusal(on: bool) {
    let report = REFUSAL_REPORT.with_borrow(Clone::clone);
    if let Some(report) = report {
        let _ = report.call1(&wasm_bindgen::JsValue::NULL, &on.into());
    }
}

/// Lives as long as a download is being refused.
struct Refusing;

impl Refusing {
    fn new() -> Self {
        REFUSING.set(REFUSING.get() + 1);
        if REFUSING.get() == 1 { tell_refusal(true); }
        Self
    }
}

impl Drop for Refusing {
    fn drop(&mut self) {
        REFUSING.set(REFUSING.get() - 1);
        if REFUSING.get() == 0 { tell_refusal(false); }
    }
}

/// While the engine waits it draws nothing and notices nothing, so at some point it has to give up.
const DRAWING_PATIENCE: Duration = Duration::from_secs(20);

/// Whether a read was given up that may work another time. What was made of the files is then incomplete.
pub fn gave_up() -> bool {
    TROUBLE.with(|trouble| trouble.borrow().ever())
}

/// For a worker of its own, which holds up nobody while it waits for the network.
pub fn wait_for_network() {
    PATIENCE.set(None);
}

pub use crate::chunks::Ticket;

pub fn take_ticket() -> Ticket {
    Ticket(MISSING.with(|missing| std::mem::take(&mut *missing.borrow_mut())))
}

pub fn ready(ticket: &Ticket) -> bool {
    PENDING.with(|pending| ticket.ready(&pending.borrow()))
}

/// Whether pieces that somebody asked for without waiting are still on their way.
pub fn waiting() -> bool {
    PENDING.with(|pending| !pending.borrow().is_empty())
}

const SPAN: u64 = 8;
const EDGE: u64 = 2;
const DEFERRED_LIMIT: u64 = 64 << 20;
/// How soon those who wait for the network notice that it is back.
const NOTICE: Duration = Duration::from_millis(250);

#[derive(Clone)]
enum Origin {
    Blob(web_sys::Blob, Rc<str>),
    Remote(Remote),
}

impl Origin {
    fn id(&self) -> Rc<str> {
        match self {
            Origin::Blob(_, id) => id.clone(),
            Origin::Remote(remote) => remote.url.clone(),
        }
    }

    fn size(&self) -> u64 {
        match self {
            Origin::Blob(blob, _) => blob.size() as u64,
            Origin::Remote(remote) => remote.size,
        }
    }
}

pub fn set_deferred(on: bool) {
    DEFERRED.with(|deferred| deferred.set(on));
}

pub fn blocked() -> bool {
    BLOCKED.with(Cell::get)
}

pub fn take_blocked() -> bool {
    BLOCKED.with(|blocked| blocked.replace(false))
}

fn read_cached(origin: &Origin, position: u64, buffer: &mut [u8]) -> io::Result<()> {
    let id = origin.id();
    let first = position / CHUNK;
    let last = (position + buffer.len() as u64 - 1) / CHUNK;
    let mut missing = false;
    for index in first..=last {
        let key = (id.clone(), index);
        match BROKEN.with(|broken| broken.borrow().get(&key).cloned()) {
            Some(Broken::Final(reason)) => return Err(io::Error::other(reason)),
            Some(Broken::Refused(again)) if Instant::now() < again => {
                lost_reads::note();
                return Err(io::ErrorKind::ConnectionAborted.into());
            }
            Some(Broken::Refused(_)) => { BROKEN.with(|broken| broken.borrow_mut().remove(&key)); }
            None => {}
        }
        if CHUNKS.with(|chunks| chunks.borrow().contains(&key)) {
            continue;
        }
        missing = true;
        MISSING.with(|list| list.borrow_mut().push(key.clone()));
        if !PENDING.with(|pending| pending.borrow().contains(&key)) {
            WANTED.with(|wanted| wanted.borrow_mut().push((origin.clone(), index)));
        }
    }
    if missing {
        BLOCKED.with(|blocked| blocked.set(true));
        return Err(io::ErrorKind::WouldBlock.into());
    }
    let mut done = 0;
    while done < buffer.len() {
        let at = position + done as u64;
        let data = CHUNKS.with(|chunks| chunks.borrow_mut().get(&(id.clone(), at / CHUNK))).ok_or(io::ErrorKind::WouldBlock)?;
        let offset = (at % CHUNK) as usize;
        let take = data.len().saturating_sub(offset).min(buffer.len() - done);
        if take == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        buffer[done..done + take].copy_from_slice(&data[offset..offset + take]);
        done += take;
    }
    Ok(())
}

pub fn want_edges(file: &File) {
    if !DEFERRED.with(Cell::get) {
        return;
    }
    let origin = match &file.file {
        Source::Blob(blob) => match file.path.as_deref() {
            Some(path) => Origin::Blob(blob.clone(), path.into()),
            None => return,
        },
        Source::Remote(remote) => Origin::Remote(remote.clone()),
    };
    let total = origin.size().div_ceil(CHUNK);
    let id = origin.id();
    let edges = (0..EDGE.min(total)).chain(total.saturating_sub(EDGE)..total);
    for index in edges {
        let key = (id.clone(), index);
        let known = CHUNKS.with(|chunks| chunks.borrow().contains(&key)) || PENDING.with(|pending| pending.borrow().contains(&key)) || BROKEN.with(|broken| broken.borrow().contains_key(&key));
        if !known {
            WANTED.with(|wanted| wanted.borrow_mut().push((origin.clone(), index)));
        }
    }
}

pub fn dispatch() {
    let mut wanted = WANTED.with(|wanted| std::mem::take(&mut *wanted.borrow_mut()));
    wanted.retain(|(origin, index)| PENDING.with(|pending| pending.borrow_mut().insert((origin.id(), *index))));
    // File by file, so that neighbouring pieces come in one answer. What was asked for first goes first.
    let mut turns = HashMap::new();
    for (origin, _) in &wanted {
        let turn = turns.len();
        turns.entry(origin.id()).or_insert(turn);
    }
    wanted.sort_by_key(|(origin, index)| (turns[&origin.id()], *index));
    let mut spans: Vec<(Origin, u64, u64)> = Vec::new();
    for (origin, index) in wanted {
        match spans.last_mut() {
            Some((current, first, last)) if current.id() == origin.id() && index == *last + 1 && index - *first < SPAN => *last = index,
            Some((current, _, last)) if current.id() == origin.id() && index == *last => {}
            _ => spans.push((origin, index, index)),
        }
    }
    for (origin, first, last) in spans {
        wasm_bindgen_futures::spawn_local(async move {
            let start = first * CHUNK;
            let end = ((last + 1) * CHUNK).min(origin.size());
            let result = match &origin {
                Origin::Blob(blob, _) => read_blob_async(blob, start, end).await.map_err(Broken::Final),
                Origin::Remote(remote) => download(remote, start, end).await,
            };
            let id = origin.id();
            for index in first..=last {
                let key = (id.clone(), index);
                PENDING.with(|pending| pending.borrow_mut().remove(&key));
                match &result {
                    Ok(bytes) => {
                        let from = ((index - first) * CHUNK) as usize;
                        let to = (from + CHUNK as usize).min(bytes.len());
                        if from < to {
                            CHUNKS.with(|chunks| chunks.borrow_mut().insert(key, Rc::new(bytes[from..to].to_vec())));
                        } else {
                            BROKEN.with(|broken| broken.borrow_mut().insert(key, Broken::Final("read past the end of the file".into())));
                        }
                    }
                    Err(reason) => {
                        if let Origin::Blob(_, path) = &origin {
                            STALE.with(|stale| { stale.borrow_mut().insert(path.to_string()); });
                        }
                        BROKEN.with(|broken| broken.borrow_mut().insert(key, reason.clone()));
                    }
                }
            }
        });
    }
}

async fn read_blob_async(blob: &web_sys::Blob, start: u64, end: u64) -> Result<Vec<u8>, String> {
    let slice = blob.slice_with_f64_and_f64(start as f64, end as f64).map_err(describe)?;
    let buffer = wasm_bindgen_futures::JsFuture::from(slice.array_buffer()).await.map_err(describe)?;
    whole(&buffer, start, end)
}

/// Asks until the server has answered. A lost connection only delays the piece, so whoever waits for it goes on afterwards.
/// An error is final. A server that keeps answering with one that may pass is asked again only after a while.
async fn download(remote: &Remote, start: u64, end: u64) -> Result<Vec<u8>, Broken> {
    let mut refusing = None;
    let mut pause = line::FIRST_PAUSE;
    let mut answers = line::Answers::default();
    loop {
        while let Some(wait) = LINE.with(|line| line.borrow_mut().wait(Instant::now())) {
            sleep(wait.min(NOTICE)).await;
        }
        let answer = match download_once(remote, start, end).await {
            Err(Failure::Passing) => None,
            Err(Failure::Final(reason)) => Some(Err(Broken::Final(reason))),
            Err(Failure::Short(reason)) => answers.short().then_some(Err(Broken::Final(reason))),
            Err(Failure::Status) => {
                let enough = answers.failed();
                if answers.refused() { refusing.get_or_insert_with(Refusing::new); }
                enough.then(|| Err(Broken::Refused(Instant::now() + REFUSED_PAUSE)))
            }
            Ok(bytes) => Some(Ok(bytes)),
        };
        if let Some(answer) = answer {
            LINE.with(|line| line.borrow_mut().answered());
            return answer;
        }
        LINE.with(|line| line.borrow_mut().failed(Instant::now()));
        // Its own pause, for a file that fails while others arrive.
        sleep(pause).await;
        pause = line::longer(pause);
    }
}

enum Failure {
    Passing,
    /// The browser can hand over the first part of an answer that was cut off as if it were all of it.
    Short(String),
    /// An answer that may be another one next time.
    Status,
    Final(String),
}

async fn download_once(remote: &Remote, start: u64, end: u64) -> Result<Vec<u8>, Failure> {
    let refused = |value| Failure::Final(describe(value));
    let started = js_sys::Date::now();
    let headers = web_sys::Headers::new().map_err(refused)?;
    headers.set("Range", &format!("bytes={start}-{}", end - 1)).map_err(refused)?;
    let init = web_sys::RequestInit::new();
    init.set_headers(&headers);
    let scope: web_sys::WorkerGlobalScope = js_sys::global().unchecked_into();
    let response: web_sys::Response = wasm_bindgen_futures::JsFuture::from(scope.fetch_with_str_and_init(&remote.url, &init)).await.map_err(|_| Failure::Passing)?.unchecked_into();
    let status = response.status();
    if status != 206 {
        return Err(if line::may_pass(status) { Failure::Status } else { Failure::Final(format!("failed to download {} (HTTP {status})", remote.url)) });
    }
    let buffer = wasm_bindgen_futures::JsFuture::from(response.array_buffer().map_err(refused)?).await.map_err(|_| Failure::Passing)?;
    let bytes = whole(&buffer, start, end).map_err(Failure::Short)?;
    STATS.with(|stats| {
        let (requests, total, ms) = stats.get();
        stats.set((requests + 1, total + bytes.len() as u64, ms + js_sys::Date::now() - started));
    });
    Ok(bytes)
}

fn describe(value: wasm_bindgen::JsValue) -> String {
    let message = value.dyn_ref::<js_sys::Error>().map(|error| String::from(error.message()));
    message.or_else(|| value.as_string()).unwrap_or_else(|| "asynchronous read failed".into())
}

fn whole(buffer: &wasm_bindgen::JsValue, start: u64, end: u64) -> Result<Vec<u8>, String> {
    let bytes = js_sys::Uint8Array::new(buffer).to_vec();
    let expected = (end - start) as usize;
    if bytes.len() != expected {
        return Err(format!("incomplete read: {} of {expected} bytes", bytes.len()));
    }
    Ok(bytes)
}

async fn sleep(time: Duration) {
    let scope: web_sys::WorkerGlobalScope = js_sys::global().unchecked_into();
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        let _ = scope.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, time.as_millis() as i32);
    });
    let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
}

fn key(path: impl AsRef<Path>) -> io::Result<String> {
    let path = path.as_ref().to_string_lossy().replace('\\', "/");
    if path.split('/').any(|part| part == "..") {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(path.trim_end_matches('/').to_lowercase())
}

pub fn mount(files: &js_sys::Array) -> Result<usize, wasm_bindgen::JsValue> {
    let mut mounted = BTreeMap::new();
    for entry in files.iter() {
        let entry = entry.dyn_into::<js_sys::Array>()?;
        let relative = entry.get(0).as_string().ok_or_else(|| wasm_bindgen::JsValue::from_str("file without a relative path"))?;
        let value = entry.get(1);
        let file = match value.dyn_into::<web_sys::File>() {
            Ok(file) => Entry::Local(file),
            Err(value) => Entry::Remote(remote(&value)?),
        };
        let (_, relative) = relative.split_once('/').ok_or_else(|| wasm_bindgen::JsValue::from_str("select the complete client folder"))?;
        let path = key(format!("/client/{relative}")).map_err(|e| wasm_bindgen::JsValue::from_str(&e.to_string()))?;
        if mounted.insert(path, file).is_some() {
            return Err(wasm_bindgen::JsValue::from_str("files with the same path ignoring case"));
        }
    }
    OPENED.with(|opened| opened.borrow_mut().clear());
    let count = mounted.len();
    FILES.with(|files| *files.borrow_mut() = mounted);
    Ok(count)
}

fn remote(value: &wasm_bindgen::JsValue) -> Result<Remote, wasm_bindgen::JsValue> {
    let url = js_sys::Reflect::get(value, &"url".into())?.as_string().ok_or_else(|| wasm_bindgen::JsValue::from_str("remote file without an address"))?;
    let size = js_sys::Reflect::get(value, &"size".into())?.as_f64().filter(|size| *size >= 0.0 && size.fract() == 0.0).ok_or_else(|| wasm_bindgen::JsValue::from_str("remote file without a size"))?;
    Ok(Remote { url: url.into(), size: size as u64 })
}

fn fetch_span(remote: &Remote, start: u64, end: u64) -> io::Result<Vec<u8>> {
    let started = js_sys::Date::now();
    let result = fetch_patiently(remote, start, end);
    let elapsed = js_sys::Date::now() - started;
    STATS.with(|stats| {
        let (requests, bytes, ms) = stats.get();
        stats.set((requests + 1, bytes + result.as_ref().map_or(0, |data| data.len() as u64), ms + elapsed));
    });
    result
}

/// Why a read that holds up the worker got nothing, like `Failure`.
enum Refusal {
    Passing,
    Short,
    Status,
    Final(io::Error),
}

/// Asks until the server has answered, like `download`, but holds up the whole worker meanwhile.
fn fetch_patiently(remote: &Remote, start: u64, end: u64) -> io::Result<Vec<u8>> {
    let started = Instant::now();
    let mut pause = line::FIRST_PAUSE;
    let mut answers = line::Answers::default();
    let mut refusing = None;
    loop {
        let enough = match fetch_range(remote, start, end) {
            Ok(bytes) => {
                TROUBLE.with(|trouble| trouble.borrow_mut().answered());
                REFUSED.with(|refused| refused.borrow_mut().remove(&remote.url));
                return Ok(bytes);
            }
            Err(Refusal::Final(reason)) => return Err(reason),
            Err(Refusal::Passing) => PATIENCE.get().is_some() && TROUBLE.with(|trouble| trouble.borrow().lasts()),
            Err(Refusal::Short) => {
                if answers.short() {
                    TROUBLE.with(|trouble| trouble.borrow_mut().cut_short());
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                false
            }
            Err(Refusal::Status) => {
                let enough = answers.failed();
                if answers.refused() { refusing.get_or_insert_with(Refusing::new); }
                enough || TROUBLE.with(|trouble| trouble.borrow().lasts()) || (PATIENCE.get().is_some() && REFUSED.with(|refused| refused.borrow().contains(&remote.url)))
            }
        };
        // `l2-catalog` reads the package again later.
        if enough || PATIENCE.get().is_some_and(|patience| started.elapsed() + pause > patience) {
            TROUBLE.with(|trouble| trouble.borrow_mut().gave_up());
            REFUSED.with(|refused| refused.borrow_mut().insert(remote.url.clone()));
            lost_reads::note();
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        block(pause);
        pause = line::longer(pause);
    }
}

/// Stops the worker for a while.
fn block(time: Duration) {
    // Only shared memory can be waited on. This is how to get some without the page being isolated from other sites.
    let sleep = || {
        let size = js_sys::Object::new();
        for (key, value) in [("initial", 1.into()), ("maximum", 1.into()), ("shared", true.into())] {
            js_sys::Reflect::set(&size, &key.into(), &value)?;
        }
        let memory = js_sys::WebAssembly::Memory::new(&size)?;
        js_sys::Atomics::wait_with_timeout(&js_sys::Int32Array::new(&memory.buffer()), 0, 0, time.as_millis() as f64)
    };
    let started = Instant::now();
    if sleep().is_err() {
        while started.elapsed() < time {
            std::hint::spin_loop();
        }
    }
}

fn fetch_range(remote: &Remote, start: u64, end: u64) -> Result<Vec<u8>, Refusal> {
    let refused = |value| Refusal::Final(js_error(value));
    let request = web_sys::XmlHttpRequest::new().map_err(refused)?;
    request.open_with_async("GET", &remote.url, false).map_err(refused)?;
    request.set_response_type(web_sys::XmlHttpRequestResponseType::Arraybuffer);
    request.set_request_header("Range", &format!("bytes={start}-{end}")).map_err(refused)?;
    request.send().map_err(|_| Refusal::Passing)?;
    let status = request.status().map_err(refused)?;
    if status == 0 { return Err(Refusal::Passing); }
    let body = request.response().map_err(refused)?;
    let bytes = js_sys::Uint8Array::new(&body).to_vec();
    let expected = (end - start + 1) as usize;
    match status {
        206 if bytes.len() == expected => Ok(bytes),
        200 if bytes.len() as u64 == remote.size => Ok(bytes[start as usize..=end as usize].to_vec()),
        404 | 403 => Err(Refusal::Final(io::ErrorKind::NotFound.into())),
        200 | 206 => Err(Refusal::Short),
        _ if line::may_pass(status) => Err(Refusal::Status),
        _ => Err(Refusal::Final(io::Error::other(format!("failed to download {} (HTTP {status}, {} bytes)", remote.url, bytes.len())))),
    }
}

fn chunk(remote: &Remote, index: u64) -> io::Result<Rc<Vec<u8>>> {
    let key = (remote.url.clone(), index);
    if let Some(data) = CHUNKS.with(|chunks| chunks.borrow_mut().get(&key)) { return Ok(data); }
    let total = remote.size.div_ceil(CHUNK);
    let sequential = index > 0 && LAST.with(|last| last.borrow().get(&remote.url) == Some(&(index - 1)));
    let last = (index + if sequential { READAHEAD } else { 1 }).min(total) - 1;
    let start = index * CHUNK;
    let span = fetch_span(remote, start, ((last + 1) * CHUNK).min(remote.size) - 1)?;
    let mut first = None;
    for block in index..=last {
        let from = ((block - index) * CHUNK) as usize;
        let data = Rc::new(span[from..(from + CHUNK as usize).min(span.len())].to_vec());
        if block == index { first = Some(data.clone()); }
        CHUNKS.with(|chunks| chunks.borrow_mut().insert((remote.url.clone(), block), data));
    }
    LAST.with(|map| map.borrow_mut().insert(remote.url.clone(), last));
    first.ok_or_else(|| io::ErrorKind::UnexpectedEof.into())
}

fn read_blob(blob: &web_sys::Blob, path: Option<&str>, start: u64, buffer: &mut [u8]) -> io::Result<()> {
    let slice = blob.slice_with_f64_and_f64(start as f64, (start + buffer.len() as u64) as f64).map_err(js_error)?;
    let reader = web_sys::FileReaderSync::new().map_err(js_error)?;
    let data = match reader.read_as_array_buffer(&slice) {
        Ok(data) => data,
        Err(error) => {
            if let Some(path) = path {
                STALE.with(|stale| { stale.borrow_mut().insert(path.to_owned()); });
            }
            return Err(js_error(error));
        }
    };
    let bytes = js_sys::Uint8Array::new(data.as_ref());
    if bytes.length() as usize != buffer.len() { return Err(io::ErrorKind::UnexpectedEof.into()); }
    bytes.copy_to(buffer);
    Ok(())
}

/// Each synchronous read of a local file costs over a millisecond whatever its size, and package
/// indexes are read a few kilobytes at a time, so small reads come from whole cached chunks.
fn local_chunk(blob: &web_sys::Blob, path: &str, index: u64) -> io::Result<Rc<Vec<u8>>> {
    let key: Piece = (path.into(), index);
    if let Some(data) = CHUNKS.with(|chunks| chunks.borrow_mut().get(&key)) { return Ok(data); }
    let start = index * CHUNK;
    let mut data = vec![0; (blob.size() as u64 - start).min(CHUNK) as usize];
    read_blob(blob, Some(path), start, &mut data)?;
    let data = Rc::new(data);
    CHUNKS.with(|chunks| chunks.borrow_mut().insert(key, data.clone()));
    Ok(data)
}

fn read_chunks(position: u64, buffer: &mut [u8], mut chunk: impl FnMut(u64) -> io::Result<Rc<Vec<u8>>>) -> io::Result<()> {
    let mut done = 0;
    while done < buffer.len() {
        let at = position + done as u64;
        let data = chunk(at / CHUNK)?;
        let offset = (at % CHUNK) as usize;
        let take = data.len().saturating_sub(offset).min(buffer.len() - done);
        if take == 0 { return Err(io::ErrorKind::UnexpectedEof.into()); }
        buffer[done..done + take].copy_from_slice(&data[offset..offset + take]);
        done += take;
    }
    Ok(())
}

fn read_direct(remote: &Remote, position: u64, buffer: &mut [u8]) -> io::Result<()> {
    let mut done = 0;
    while done < buffer.len() {
        let start = position + done as u64;
        let take = (buffer.len() - done).min(DIRECT as usize);
        let bytes = fetch_span(remote, start, start + take as u64 - 1)?;
        buffer[done..done + take].copy_from_slice(&bytes);
        done += take;
    }
    Ok(())
}

pub fn remote_stats() -> (u64, u64, f64) { STATS.with(Cell::get) }

pub fn replace(relative: &str, file: &wasm_bindgen::JsValue) -> bool {
    let Ok(file) = file.clone().dyn_into::<web_sys::File>() else { return false };
    let Ok(path) = key(format!("/client/{relative}")) else { return false };
    FILES.with(|files| {
        let mut files = files.borrow_mut();
        let Some(entry) = files.get_mut(&path) else { return false };
        let replaceable = matches!(&*entry, Entry::Remote(remote) if remote.size == file.size() as u64);
        if replaceable { *entry = Entry::Local(file); }
        replaceable
    })
}

/// `Path::exists` always answers "no" in a browser.
pub fn exists(path: impl AsRef<Path>) -> io::Result<bool> {
    let path = key(path)?;
    Ok(FILES.with(|files| files.borrow().contains_key(&path)) || is_dir(path))
}

pub fn is_dir(path: impl AsRef<Path>) -> bool {
    let Ok(prefix) = key(path).map(|path| format!("{path}/")) else { return false };
    FILES.with(|files| files.borrow().range(prefix.clone()..).next().is_some_and(|(path, _)| path.starts_with(&prefix)))
}

pub struct DirEntry(PathBuf);

impl DirEntry {
    pub fn path(&self) -> PathBuf { self.0.clone() }
}

pub fn read_dir(path: impl AsRef<Path>) -> io::Result<std::vec::IntoIter<io::Result<DirEntry>>> {
    let prefix = format!("{}/", key(path)?);
    FILES.with(|files| {
        let files = files.borrow();
        let children: BTreeSet<_> = files.range(prefix.clone()..).take_while(|(path, _)| path.starts_with(&prefix))
            .filter_map(|(path, _)| path[prefix.len()..].split('/').next())
            .map(|name| PathBuf::from(format!("{prefix}{name}"))).collect();
        if children.is_empty() { return Err(io::ErrorKind::NotFound.into()); }
        Ok(children.into_iter().map(|path| Ok(DirEntry(path))).collect::<Vec<_>>().into_iter())
    })
}

enum Source {
    Blob(web_sys::Blob),
    Remote(Remote),
}

impl Source {
    fn size(&self) -> u64 {
        match self {
            Source::Blob(blob) => blob.size() as u64,
            Source::Remote(remote) => remote.size,
        }
    }
}

pub struct File {
    file: Source,
    position: u64,
    path: Option<String>,
}

pub struct Metadata { len: u64 }

impl Metadata {
    pub fn len(&self) -> u64 { self.len }
    pub fn is_empty(&self) -> bool { self.len == 0 }
}

impl File {
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = key(path)?;
        let file = FILES.with(|files| files.borrow().get(&path).cloned()).ok_or(io::ErrorKind::NotFound)?;
        OPENED.with(|opened| { opened.borrow_mut().insert(path.clone()); });
        let (source, local) = match file {
            Entry::Local(file) => (Source::Blob(file.into()), true),
            Entry::Remote(remote) => (Source::Remote(remote), false),
        };
        Ok(Self { file: source, position: 0, path: local.then_some(path) })
    }

    pub fn from_blob(file: web_sys::Blob) -> Self { Self { file: Source::Blob(file), position: 0, path: None } }

    pub fn metadata(&self) -> io::Result<Metadata> { Ok(Metadata { len: self.file.size() }) }
}

impl Read for File {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = buffer.len().min(self.file.size().saturating_sub(self.position) as usize);
        if count == 0 { return Ok(0); }
        if DEFERRED.with(Cell::get) && (count as u64) <= DEFERRED_LIMIT {
            let origin = match &self.file {
                Source::Blob(blob) => self.path.as_deref().map(|path| Origin::Blob(blob.clone(), path.into())),
                Source::Remote(remote) => Some(Origin::Remote(remote.clone())),
            };
            if let Some(origin) = origin {
                read_cached(&origin, self.position, &mut buffer[..count])?;
                self.position += count as u64;
                return Ok(count);
            }
        }
        let buffer = &mut buffer[..count];
        match (&self.file, self.path.as_deref()) {
            (Source::Blob(blob), Some(path)) if (count as u64) < CHUNK => read_chunks(self.position, buffer, |index| local_chunk(blob, path, index))?,
            (Source::Blob(blob), path) => read_blob(blob, path, self.position, buffer)?,
            (Source::Remote(remote), _) if count as u64 >= 4 * CHUNK => read_direct(remote, self.position, buffer)?,
            (Source::Remote(remote), _) => read_chunks(self.position, buffer, |index| chunk(remote, index))?,
        }
        self.position += count as u64;
        Ok(count)
    }
}

impl Seek for File {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let position = match from {
            SeekFrom::Start(position) => Some(position),
            SeekFrom::Current(offset) => self.position.checked_add_signed(offset),
            SeekFrom::End(offset) => self.file.size().checked_add_signed(offset),
        }.ok_or(io::ErrorKind::InvalidInput)?;
        self.position = position;
        Ok(position)
    }
}

pub fn read(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    let mut bytes = vec![0; file.metadata()?.len() as usize];
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

pub fn write(_path: impl AsRef<Path>, _bytes: impl AsRef<[u8]>) -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::PermissionDenied, "the client folder is read-only in the browser"))
}

fn js_error(value: wasm_bindgen::JsValue) -> io::Error {
    io::Error::other(value.as_string().unwrap_or_else(|| "failed to read a local file".into()))
}

pub fn take_stale_paths() -> Vec<String> {
    STALE.with(|stale| std::mem::take(&mut *stale.borrow_mut()).into_iter().map(|path| path.trim_start_matches("/client/").to_owned()).collect())
}

pub fn refresh(relative: &str, file: &wasm_bindgen::JsValue) -> bool {
    let Ok(file) = file.clone().dyn_into::<web_sys::File>() else { return false };
    let Ok(path) = key(format!("/client/{relative}")) else { return false };
    FILES.with(|files| {
        let mut files = files.borrow_mut();
        let Some(entry) = files.get_mut(&path) else { return false };
        let local = matches!(&*entry, Entry::Local(_));
        if local {
            *entry = Entry::Local(file);
            CHUNKS.with(|chunks| chunks.borrow_mut().forget(&path));
            BROKEN.with(|broken| broken.borrow_mut().retain(|(id, _), _| **id != *path));
        }
        local
    })
}

pub fn opened_paths() -> Vec<String> { OPENED.with(|opened| opened.borrow().iter().cloned().collect()) }
