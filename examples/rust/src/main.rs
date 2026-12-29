//! An ordinary program. Nothing in here is special for Minux, and it also runs on Linux.
//! It counts words in files, each file in a thread of its own.

use std::{collections::HashMap, env, fs, io, process::ExitCode, thread};

fn count(path: &str) -> io::Result<HashMap<String, usize>> {
    let mut words = HashMap::new();
    for word in fs::read_to_string(path)?.split_whitespace() {
        *words.entry(word.to_owned()).or_default() += 1;
    }
    Ok(words)
}

fn main() -> ExitCode {
    // `--also=FILE` is one more file, which an `arguments` line doesn't know about.
    let paths: Vec<String> = env::args()
        .skip(1)
        .map(|path| path.trim_start_matches("--also=").to_owned())
        .collect();
    if paths.is_empty() {
        eprintln!("usage: words FILE...");
        return ExitCode::FAILURE;
    }
    let mut all: HashMap<String, usize> = HashMap::new();
    let mut result = ExitCode::SUCCESS;
    thread::scope(|scope| {
        let threads: Vec<_> = paths
            .iter()
            .map(|path| (path, scope.spawn(move || count(path))))
            .collect();
        for (path, thread) in threads {
            match thread.join().expect("the thread panicked") {
                Ok(words) => words
                    .into_iter()
                    .for_each(|(word, count)| *all.entry(word).or_default() += count),
                Err(error) => {
                    eprintln!("words: {path}: {error}");
                    result = ExitCode::FAILURE;
                }
            }
        }
    });
    let mut all: Vec<_> = all.into_iter().collect();
    all.sort_by(|(a, x), (b, y)| y.cmp(x).then(a.cmp(b)));
    for (word, count) in all {
        println!("{count} {word}");
    }
    result
}
