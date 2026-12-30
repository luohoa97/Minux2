//! Decides whether a program that was compiled with older headers of the C library still
//! fits, so that one new function there doesn't mean that all of Qt gets compiled again.
//!
//! It does if everything that was in a header is still there, word for word and in the same
//! order. Then no structure, number or function that the program knows is another one.

/// Whether `new` only has more in it than `old`.
pub fn only_adds(old: &str, new: &str) -> bool {
    let mut new = items(new).into_iter();
    items(old)
        .into_iter()
        .all(|old| new.any(|item| item == old))
}

/// A declaration, or a line for the preprocessor, and the conditions that it's under.
#[derive(Debug, PartialEq)]
struct Item {
    conditions: Vec<String>,
    text: String,
}

/// Splits a header into its parts. What is in braces belongs to the part that it's in, so a
/// structure with one more field is another part.
fn items(header: &str) -> Vec<Item> {
    let header = without_comments(&header.replace("\\\n", " "));
    let mut conditions: Vec<String> = Vec::new();
    let mut all = Vec::new();
    let mut text = String::new();
    let mut depth = 0_usize;
    let mut is_function = false;
    for line in header.lines() {
        let line = line.trim();
        if line.starts_with('#') && text.trim().is_empty() {
            let (word, rest) = directive(line);
            match word {
                "if" | "ifdef" | "ifndef" => conditions.push(format!("{word} {rest}")),
                // The one before has to be another one for this.
                "elif" | "else" => {
                    let before = conditions.pop().unwrap_or_default();
                    conditions.push(format!("{before}, {word} {rest}"));
                }
                "endif" => drop(conditions.pop()),
                _ => all.push(Item {
                    conditions: conditions.clone(),
                    text: format!("#{word} {rest}"),
                }),
            }
            continue;
        }
        for c in line.chars() {
            let mut is_done = false;
            match c {
                '{' if depth == 0 && words(&text) == "extern \"C\"" => is_done = true,
                '{' => {
                    is_function |= depth == 0 && text.trim_end().ends_with(')');
                    depth += 1;
                }
                // The end of `extern "C"` has none before it.
                '}' if depth == 0 => is_done = true,
                '}' => {
                    depth -= 1;
                    is_done = depth == 0 && is_function;
                }
                ';' => is_done = depth == 0,
                _ => {}
            }
            text.push(c);
            if is_done {
                all.push(Item {
                    conditions: conditions.clone(),
                    text: words(&text),
                });
                text.clear();
                is_function = false;
            }
        }
        // So that a directive in a structure can't mix with what's around it.
        text.push('\n');
    }
    if !text.trim().is_empty() {
        all.push(Item {
            conditions,
            text: words(&text),
        });
    }
    all
}

/// The name of a directive, and what follows.
fn directive(line: &str) -> (&str, String) {
    let line = line.trim_start_matches('#').trim_start();
    let end = line.find(|c: char| !c.is_ascii_alphabetic());
    let (word, rest) = line.split_at(end.unwrap_or(line.len()));
    (word, words(rest))
}

fn words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn without_comments(text: &str) -> String {
    let mut result = String::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let length = if rest.starts_with("/*") {
            // A space, so that two words don't become one.
            result.push(' ');
            rest.find("*/").map_or(rest.len(), |end| end + 2)
        } else if rest.starts_with("//") {
            rest.find('\n').unwrap_or(rest.len())
        } else if c == '"' || c == '\'' {
            let length = quoted(rest, c);
            result.push_str(&rest[..length]);
            length
        } else {
            result.push(c);
            c.len_utf8()
        };
        rest = &rest[length..];
    }
    result
}

/// How long the text in quotes is that this starts with. It ends with the line at the latest.
fn quoted(text: &str, quote: char) -> usize {
    let mut is_escaped = false;
    for (i, c) in text.char_indices().skip(1) {
        match c {
            '\n' => return i,
            _ if is_escaped => is_escaped = false,
            '\\' => is_escaped = true,
            _ if c == quote => return i + 1,
            _ => {}
        }
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = r#"
#ifndef _THING_H
#define _THING_H
#ifdef __cplusplus
extern "C" {
#endif
/* A thing; with { a comment. */
struct thing {
    int a;
};
typedef struct { int x; } other;
#define SIZE 4
int one(struct thing *thing);
static inline int two(void)
{
    return 2;
}
#ifdef __cplusplus
}
#endif
#endif
"#;

    fn with(from: &str, to: &str) -> String {
        assert!(OLD.contains(from));
        OLD.replace(from, to)
    }

    #[test]
    fn more_is_fine() {
        assert!(only_adds(OLD, OLD));
        for new in [
            // As `sched_getaffinity` came into `sched.h`.
            "typedef struct {\n unsigned long bits[16];\n} set;\nint three(set *set);\n\
             #define ZERO(set) memset((set), 0, \\\n sizeof(set))\n\
             static inline int four(void)\n{\n if (1) { return 4; }\n return 2;\n}\n",
            "#ifdef _GNU_SOURCE\nint three(void);\n#else\nint four(void);\n#endif\n",
            "#include <stddef.h>\n",
            "// It's one.\n",
        ] {
            let new = with("int one(", &format!("{new}int one("));
            assert!(only_adds(OLD, &new), "{new}");
            assert!(!only_adds(&new, OLD) || new.contains("//"));
        }
        assert!(only_adds(
            OLD,
            &with("/* A thing; with { a comment. */", "/* It's } */")
        ));
        assert!(only_adds(OLD, &with("int one(struct", "int\n  one(struct")));
    }

    #[test]
    fn changes_are_not() {
        for (from, to) in [
            ("int a;", "int a;\n int b;"),
            ("int a;", "long a;"),
            ("int x; }", "int x; int y; }"),
            ("SIZE 4", "SIZE 5"),
            ("int one(struct thing *thing);", ""),
            (
                "int one(struct thing *thing);",
                "int one(struct thing *thing, int more);",
            ),
            ("return 2;", "return 3;"),
            ("struct thing {", "#ifdef NEW\nstruct thing {"),
            ("#define SIZE 4", "#ifdef NEW\n#define SIZE 4\n#endif"),
            (
                "#define SIZE 4",
                "#ifdef NEW\n#define SIZE 5\n#else\n#define SIZE 4\n#endif",
            ),
            ("int a;", "#ifdef NEW\n int b;\n#endif\n int a;"),
        ] {
            assert!(!only_adds(OLD, &with(from, to)), "{to}");
        }
        // Another order can be another meaning.
        assert!(!only_adds(
            "#define A 1\n#define B A\n",
            "#define B A\n#define A 1\n"
        ));
    }
}
