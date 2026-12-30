//! Remembers how an object file was made, to tell whether it would come out the same.
//!
//! Beside each object is a record: a hash of the compiler and all of its arguments, and
//! every file that it read, with size and time. The compiler lists those itself. A new
//! header could hide another one with the same name, so the names of all headers count
//! too.
//!
//! Nearly everything reads some header of the C library, and those keep getting more
//! functions. So there's also a copy of each of them, as it was when an object read it. If
//! the one of today only has more in it, the object stays, see [`crate::headers`].

use crate::headers::only_adds;
use std::{
    collections::HashMap,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

/// The C library's headers.
pub struct Headers {
    directory: PathBuf,
    /// Has the copies.
    copies: PathBuf,
    /// Copies that were compared already, and whether what they were made from still fits.
    compared: Mutex<HashMap<PathBuf, bool>>,
}

impl Headers {
    pub fn new(directory: PathBuf, copies: PathBuf) -> Self {
        fs::create_dir_all(&copies).unwrap();
        Self {
            directory,
            copies,
            compared: Mutex::default(),
        }
    }

    /// Where the copy of a header is. `None` for all other files, and for the C++ library's
    /// headers: one more function there can change which one gets called.
    fn copy_of(&self, path: &str, state: &str) -> Option<PathBuf> {
        let name = Path::new(path).strip_prefix(&self.directory).ok()?;
        if name.starts_with("c++") {
            return None;
        }
        let name = name.to_str()?.replace('/', "+");
        Some(self.copies.join(format!("{name}-{state}")))
    }

    /// Keeps a copy of a header.
    fn keep(&self, path: &str, state: &str) {
        let Some(copy) = self.copy_of(path, state) else {
            return;
        };
        let mut compared = self.compared.lock().unwrap();
        if !copy.exists() {
            // It's only there once it's whole.
            let new = self.copies.join("new");
            fs::copy(path, &new).unwrap();
            fs::rename(new, &copy).unwrap();
        }
        compared.insert(copy, true);
    }

    /// Whether a file that has changed since only got more in it.
    fn only_grew(&self, path: &str, old: &str) -> bool {
        let Some(copy) = self.copy_of(path, old) else {
            return false;
        };
        let mut compared = self.compared.lock().unwrap();
        if let Some(&fits) = compared.get(&copy) {
            return fits;
        }
        let texts = fs::read_to_string(&copy).and_then(|old| Ok((old, fs::read_to_string(path)?)));
        let fits = texts.is_ok_and(|(old, new)| only_adds(&old, &new));
        compared.insert(copy, fits);
        fits
    }
}

pub struct Record {
    id: String,
}

/// What is the same for all files of a library.
pub fn setup(compiler: &[u8], includes: &[PathBuf]) -> u64 {
    let mut hasher = DefaultHasher::new();
    compiler.hash(&mut hasher);
    names(includes).hash(&mut hasher);
    hasher.finish()
}

/// Everything in these directories and those below.
pub fn names(includes: &[PathBuf]) -> Vec<PathBuf> {
    let mut names = Vec::new();
    let mut directories = includes.to_vec();
    while let Some(directory) = directories.pop() {
        // Compilers don't mind if one is missing.
        for entry in fs::read_dir(directory).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                directories.push(path.clone());
            }
            names.push(path);
        }
    }
    names.sort();
    names
}

impl Record {
    pub fn new(setup: &u64, arguments: &[String]) -> Self {
        let mut hasher = DefaultHasher::new();
        (setup, arguments).hash(&mut hasher);
        Self {
            id: format!("{:016x}", hasher.finish()),
        }
    }

    /// Another way to compile the same file gets another name.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The files that the object was made from, if they are all still the same.
    pub fn up_to_date(&self, object: &Path, headers: &Headers) -> Option<Vec<String>> {
        let text = fs::read_to_string(object.with_extension("made")).ok()?;
        if !object.exists() {
            return None;
        }
        let file = |line: &str| {
            let (state, path) = line.split_once(' ')?;
            let is_same = State::of(path)?.0 == state || headers.only_grew(path, state);
            is_same.then(|| path.to_owned())
        };
        text.lines().map(file).collect()
    }

    /// Has `run` make the object and write the list of what it read, in the format of
    /// `make`. Returns that list.
    pub fn compile(
        &self,
        object: &Path,
        headers: &Headers,
        run: impl FnOnce(&Path),
    ) -> Vec<String> {
        let record = object.with_extension("made");
        // If this stops halfway, the object doesn't count.
        let _ = fs::remove_file(&record);
        let start = SystemTime::now();
        let list = object.with_extension("d");
        run(&list);
        let used = files_in(&fs::read_to_string(list).unwrap());
        let line = |path: &String| {
            let State(state, changed) = State::of(path)?;
            // The compiler may have read what was there before.
            if changed >= start {
                return None;
            }
            headers.keep(path, &state);
            Some(format!("{state} {path}\n"))
        };
        if let Some(text) = used.iter().map(line).collect::<Option<String>>() {
            fs::write(record, text).unwrap();
        }
        used
    }
}

/// The size and the time of the last change, as text and only the time.
struct State(String, SystemTime);

impl State {
    fn of(path: &str) -> Option<Self> {
        let data = fs::metadata(path).ok()?;
        let changed = data.modified().ok()?;
        let time = changed.duration_since(UNIX_EPOCH).ok()?.as_nanos();
        Some(Self(format!("{}-{time}", data.len()), changed))
    }
}

/// The files after the colon in `object: file file \`.
fn files_in(list: &str) -> Vec<String> {
    let (_, list) = list.split_once(": ").unwrap();
    let mut files = vec![String::new()];
    let mut characters = list.chars().peekable();
    while let Some(c) = characters.next() {
        match (c, characters.peek()) {
            ('\\', Some(' ' | '#')) | ('$', Some('$')) => {
                files.last_mut().unwrap().extend(characters.next());
            }
            ('\\', Some('\n')) => {}
            (' ' | '\n', _) => files.push(String::new()),
            _ => files.last_mut().unwrap().push(c),
        }
    }
    files.retain(|file| !file.is_empty());
    files
}

#[test]
fn reads_lists() {
    let list = "out/a.o: src/a.c \\\n src/with\\ space.h \\\n b$$.h\n";
    assert_eq!(files_in(list), ["src/a.c", "src/with space.h", "b$.h"]);
}

#[test]
fn notices_changes() {
    let dir = std::env::temp_dir().join(format!("build-c-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let (source, object) = (dir.join("a.c"), dir.join("a.o"));
    let source_text = source.to_str().unwrap().to_owned();
    let headers = Headers::new(dir.join("libc"), dir.join("copies"));
    let make = |record: &Record| {
        record.compile(&object, &headers, |list| {
            fs::write(&object, "").unwrap();
            fs::write(list, format!("a.o: {source_text}\n")).unwrap();
        })
    };
    let record = Record::new(&setup(b"cc", std::slice::from_ref(&dir)), &[]);
    let old = SystemTime::now() - std::time::Duration::from_secs(60);
    let change = |text: &str, time| {
        fs::write(&source, text).unwrap();
        fs::File::options()
            .write(true)
            .open(&source)
            .unwrap()
            .set_modified(time)
            .unwrap();
    };
    change("one", old);
    assert_eq!(record.up_to_date(&object, &headers), None);
    make(&record);
    assert_eq!(
        record.up_to_date(&object, &headers),
        Some(vec![source_text.clone()])
    );
    // Also if the new one is older, as from an archive.
    change("two", old - std::time::Duration::from_secs(60));
    assert_eq!(record.up_to_date(&object, &headers), None);
    // Changed while the compiler ran.
    change(
        "three",
        SystemTime::now() + std::time::Duration::from_secs(60),
    );
    make(&record);
    assert_eq!(record.up_to_date(&object, &headers), None);
    // A new header.
    let before = setup(b"cc", std::slice::from_ref(&dir));
    fs::write(dir.join("new.h"), "").unwrap();
    assert_ne!(before, setup(b"cc", std::slice::from_ref(&dir)));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn headers_may_grow() {
    let dir = std::env::temp_dir().join(format!("build-c-headers-{}", std::process::id()));
    let libc = dir.join("libc");
    fs::create_dir_all(libc.join("c++")).unwrap();
    let object = dir.join("a.o");
    let mut time = SystemTime::now() - std::time::Duration::from_secs(60);
    let mut write = |path: &Path, text: &str| {
        time += std::time::Duration::from_secs(1);
        fs::write(path, text).unwrap();
        let file = fs::File::options().write(true).open(path).unwrap();
        file.set_modified(time).unwrap();
    };
    // Each build starts with a new one of these.
    let headers = || Headers::new(libc.clone(), dir.join("copies"));
    let record = Record::new(&0, &[]);
    for (header, may_grow) in [
        (libc.join("a.h"), true),
        (libc.join("c++/a.h"), false),
        (dir.join("a.h"), false),
    ] {
        write(&header, "int one(void);\n");
        record.compile(&object, &headers(), |list| {
            fs::write(&object, "").unwrap();
            fs::write(list, format!("a.o: {}\n", header.display())).unwrap();
        });
        let is_current = || record.up_to_date(&object, &headers()).is_some();
        assert!(is_current());
        write(&header, "int one(void);\nint two(void);\n");
        assert_eq!(is_current(), may_grow);
        // And once more, still compared with what the object was made from.
        write(&header, "int three(void);\nint one(void);\n");
        assert_eq!(is_current(), may_grow);
        write(&header, "int one(int);\nint two(void);\n");
        assert!(!is_current());
    }
    fs::remove_dir_all(dir).unwrap();
}
