//! Remembers how an object file was made, to tell whether it would come out the same.
//!
//! Beside each object is a record: a hash of the compiler and all of its arguments, and
//! every file that it read, with size and time. The compiler lists those itself. A new
//! header could hide another one with the same name, so the names of all headers count
//! too.

use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub struct Record {
    id: String,
}

/// What is the same for all files of a library.
pub fn setup(compiler: &[u8], includes: &[PathBuf]) -> u64 {
    let mut hasher = DefaultHasher::new();
    compiler.hash(&mut hasher);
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
    names.hash(&mut hasher);
    hasher.finish()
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
    pub fn up_to_date(&self, object: &Path) -> Option<Vec<String>> {
        let text = fs::read_to_string(object.with_extension("made")).ok()?;
        if !object.exists() {
            return None;
        }
        let file = |line: &str| {
            let (state, path) = line.split_once(' ')?;
            (State::of(path)?.0 == state).then(|| path.to_owned())
        };
        text.lines().map(file).collect()
    }

    /// Has `run` make the object and write the list of what it read, in the format of
    /// `make`. Returns that list.
    pub fn compile(&self, object: &Path, run: impl FnOnce(&Path)) -> Vec<String> {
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
            (changed < start).then(|| format!("{state} {path}\n"))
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
    let make = |record: &Record| {
        record.compile(&object, |list| {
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
    assert_eq!(record.up_to_date(&object), None);
    make(&record);
    assert_eq!(record.up_to_date(&object), Some(vec![source_text.clone()]));
    // Also if the new one is older, as from an archive.
    change("two", old - std::time::Duration::from_secs(60));
    assert_eq!(record.up_to_date(&object), None);
    // Changed while the compiler ran.
    change(
        "three",
        SystemTime::now() + std::time::Duration::from_secs(60),
    );
    make(&record);
    assert_eq!(record.up_to_date(&object), None);
    // A new header.
    let before = setup(b"cc", std::slice::from_ref(&dir));
    fs::write(dir.join("new.h"), "").unwrap();
    assert_ne!(before, setup(b"cc", std::slice::from_ref(&dir)));
    fs::remove_dir_all(dir).unwrap();
}
