//! Which of a command's arguments are files, and what it does with them. Whoever starts
//! it hands it those files, and no others.
//!
//! That's a line such as `arguments head tail: -nc read` in the file of needs: the names
//! of commands, and then rules. `tar+x` is only for `tar` with the option `-x`. The first line
//! that fits counts, and it has to know which options have values, like all the others.
//!
//! Each argument that isn't an option takes the next of these, and the last one is for
//! all that are left:
//!
//! - `text`: not a file. `text-ef` is only there without the options `-e` and `-f`.
//! - `read`, `write`, `folder`, `into` or `make`: a file, see [`Mode`]. `read:.` is the
//!   current directory if there's no argument for it.
//! - `last=write`: for the last argument, if there are at least two. `last-t=write` is
//!   only there without the option `-t`.
//!
//! These are for options, and `-nc` stands for both `-n` and `-c`. A long one has two
//! dashes:
//!
//! - `-n`: a value comes with it, which isn't a file.
//! - `-o=write`: the same, but it's a file.
//! - `-i?folder`: with it, the last rule from above has this mode instead. What follows in
//!   the same argument isn't another option.
//! - `-c+read`: with it, the command gets the current directory too.
//! - `-r.=read`: the same, but only without any files in the arguments.
//!
//! And the rest:
//!
//! - `words`: there are no options.
//! - `expression`: files are only before the first option, and options are whole words
//!   with one dash, as for `find`.
//! - `command`: the first argument is another command, with its own rules.
//! - `bundle`: the first argument has options even without a dash, as in `tar xf a`. Their
//!   values are the arguments after it.
//! - `current=write`: the command gets the current directory too, unless one of its options
//!   has a file with the mode `into`, because that's where everything goes then.
//!
//! An option that has no rule makes no difference, and `-` is never a file.

/// What a command does with a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Only reads it, and what is in it if that's a directory.
    Read,
    /// Changes it. If it isn't there yet, the command makes it, which takes the directory
    /// that it will be in.
    Write,
    /// Removes or renames it, or makes some whose names start like that. All of it takes
    /// the directory that it's in.
    Folder,
    /// Puts something there: into it if it's a directory, or else in its place, which
    /// takes the directory that it's in.
    Into,
    /// Makes directories on the way to it, which takes the last one that is there.
    Make,
}

impl Mode {
    fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "read" => Self::Read,
            "write" => Self::Write,
            "folder" => Self::Folder,
            "into" => Self::Into,
            "make" => Self::Make,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Effect {
    Value,
    File(Mode),
    Instead(Mode),
    Current(Mode),
    CurrentWithoutFiles(Mode),
}

#[derive(Clone, Copy)]
enum Rule<'a> {
    /// Not there with one of these options.
    Text(&'a str),
    /// With what it is if there's no argument for it.
    File(Mode, Option<&'a str>),
    Last(&'a str, Mode),
    /// With its dashes.
    Option(&'a str, Effect),
    Words,
    Expression,
    Command,
    Bundle,
    /// Not with an option that says where else.
    Current(Mode),
}

impl<'a> Rule<'a> {
    fn parse(text: &'a str) -> Option<Self> {
        if text.starts_with('-') {
            let end = text.find(['=', '?', '+', '.']).unwrap_or(text.len());
            let (name, rest) = text.split_at(end);
            let letters = name.trim_start_matches('-');
            let is_right = |c: char| c.is_ascii_alphanumeric() || c == '-';
            if letters.is_empty() || !letters.chars().all(is_right) {
                return None;
            }
            let effect = if rest.is_empty() {
                Effect::Value
            } else if let Some(mode) = rest.strip_prefix(".=") {
                Effect::CurrentWithoutFiles(Mode::parse(mode)?)
            } else {
                let mode = Mode::parse(&rest[1..])?;
                match rest.as_bytes()[0] {
                    b'=' => Effect::File(mode),
                    b'?' => Effect::Instead(mode),
                    b'+' => Effect::Current(mode),
                    _ => return None,
                }
            };
            return Some(Self::Option(name, effect));
        }
        if let Some(rest) = text.strip_prefix("last") {
            let (options, mode) = rest.split_once('=')?;
            return Some(Self::Last(without(options)?, Mode::parse(mode)?));
        }
        if let Some(mode) = text.strip_prefix("current=") {
            return Mode::parse(mode).map(Self::Current);
        }
        if let Some(rest) = text.strip_prefix("text") {
            return without(rest).map(Self::Text);
        }
        Some(match text {
            "words" => Self::Words,
            "expression" => Self::Expression,
            "command" => Self::Command,
            "bundle" => Self::Bundle,
            _ => match text.split_once(':') {
                Some((_, "")) => return None,
                Some((mode, other)) => Self::File(Mode::parse(mode)?, Some(other)),
                None => Self::File(Mode::parse(text)?, None),
            },
        })
    }
}

/// The letters after a dash, or none.
fn without(text: &str) -> Option<&str> {
    if text.is_empty() {
        return Some(text);
    }
    text.strip_prefix('-').filter(|letters| !letters.is_empty())
}

/// The rules of one command. The default has none, so nothing is a file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Arguments<'a>(&'a str);

enum Part<'w> {
    /// A letter or a long name, and the value if it has one.
    Option(Effect, Option<&'w str>),
    Word(&'w str),
}

impl<'a> Arguments<'a> {
    /// Reads what comes after `arguments`: the names, and the rules.
    pub(crate) fn parse(line: &'a str) -> Option<(&'a str, Self)> {
        let (names, rules) = line.split_once(':')?;
        let mut all = rules.split_whitespace().peekable();
        let is_right = all.peek().is_some() && all.all(|rule| Rule::parse(rule).is_some());
        (is_right && !names.trim().is_empty()).then_some((names, Self(rules)))
    }

    fn rules(self) -> impl Iterator<Item = Rule<'a>> + Clone {
        self.0.split_whitespace().filter_map(Rule::parse)
    }

    /// Whether the first argument is the command that counts.
    pub fn is_other_command(self) -> bool {
        self.rules().any(|rule| matches!(rule, Rule::Command))
    }

    /// Whether one of the names before the rules is for this command with these arguments.
    pub(crate) fn fits(self, names: &str, command: &str, arguments: &[&str]) -> bool {
        names.split_whitespace().any(|name| {
            let (name, options) = name.split_once('+').unwrap_or((name, ""));
            name == command && options.chars().all(|option| self.has(option, arguments))
        })
    }

    fn has(self, option: char, arguments: &[&str]) -> bool {
        let mut has = false;
        self.walk(arguments, |_| {}, |letter| has |= letter == option);
        has
    }

    fn effect(self, is_it: impl Fn(&str) -> bool) -> Option<Effect> {
        self.rules().find_map(|rule| match rule {
            Rule::Option(name, effect) if is_it(name) => Some(effect),
            _ => None,
        })
    }

    fn effect_of_letter(self, letter: char) -> Option<Effect> {
        let has = |name: &str| !name.starts_with("--") && name[1..].contains(letter);
        self.effect(has)
    }

    /// Goes through the arguments after the command's name. `letters` gets each short
    /// option, also those without a rule.
    fn walk<'w>(
        self,
        arguments: &[&'w str],
        mut part: impl FnMut(Part<'w>),
        mut letters: impl FnMut(char),
    ) {
        let has_options = !self.rules().any(|rule| matches!(rule, Rule::Words));
        let is_expression = self.rules().any(|rule| matches!(rule, Rule::Expression));
        let mut all = arguments.iter().copied();
        let is_bundle = self.rules().any(|rule| matches!(rule, Rule::Bundle));
        let first = arguments.first().filter(|word| !word.starts_with('-'));
        if let Some(word) = first.filter(|_| is_bundle) {
            all.next();
            for letter in word.chars() {
                letters(letter);
                if let Some(effect) = self.effect_of_letter(letter) {
                    let takes = matches!(effect, Effect::Value | Effect::File(_));
                    part(Part::Option(effect, takes.then(|| all.next()).flatten()));
                }
            }
        }
        while let Some(word) = all.next() {
            if !has_options || word == "-" || !word.starts_with('-') {
                if is_expression && matches!(word, "(" | "!") {
                    break;
                }
                part(Part::Word(word));
            } else if is_expression {
                // Only `-H` and `-L` can come before the files.
                if word.len() > 2 {
                    self.walk_expression(word, all, part);
                    return;
                }
            } else if word == "--" {
                all.by_ref().for_each(|word| part(Part::Word(word)));
            } else if word.starts_with("--") {
                let (name, value) = match word.split_once('=') {
                    Some((name, value)) => (name, Some(value)),
                    None => (word, None),
                };
                let Some(effect) = self.effect(|other| other == name) else {
                    continue;
                };
                let takes = matches!(effect, Effect::Value | Effect::File(_));
                let value = value.or_else(|| takes.then(|| all.next()).flatten());
                part(Part::Option(effect, value));
            } else {
                for (at, letter) in word.char_indices().skip(1) {
                    letters(letter);
                    let Some(effect) = self.effect_of_letter(letter) else {
                        continue;
                    };
                    match effect {
                        Effect::Value | Effect::File(_) => {
                            let rest = &word[at + letter.len_utf8()..];
                            let value = Some(rest).filter(|rest| !rest.is_empty());
                            part(Part::Option(effect, value.or_else(|| all.next())));
                            break;
                        }
                        Effect::Instead(_) => {
                            part(Part::Option(effect, None));
                            break;
                        }
                        _ => part(Part::Option(effect, None)),
                    }
                }
            }
        }
    }

    fn walk_expression<'w>(
        self,
        first: &'w str,
        rest: impl Iterator<Item = &'w str>,
        mut part: impl FnMut(Part<'w>),
    ) {
        let mut all = [first].into_iter().chain(rest);
        while let Some(word) = all.next() {
            if let Some(effect) = self.effect(|name| name == word) {
                let takes = matches!(effect, Effect::Value | Effect::File(_));
                part(Part::Option(effect, takes.then(|| all.next()).flatten()));
            }
        }
    }

    /// Calls `f` with each file among the arguments, which start after the command's
    /// name. The current directory is `.`.
    pub fn files<'w>(self, arguments: &[&'w str], mut f: impl FnMut(&'w str, Mode))
    where
        'a: 'w,
    {
        let has_any = |options: &str| {
            let mut any = false;
            let letters = |letter| any |= options.contains(letter);
            self.walk(arguments, |_| {}, letters);
            any
        };
        let mut words = 0;
        let mut instead = None;
        let count = |part: Part| match part {
            Part::Word(_) => words += 1,
            Part::Option(Effect::Instead(mode), _) => instead = Some(mode),
            Part::Option(..) => {}
        };
        self.walk(arguments, count, |_| {});
        let mut last = self.rules().find_map(|rule| match rule {
            Rule::Last(options, mode) if words > 1 && !has_any(options) => Some(mode),
            _ => None,
        });
        // What each argument is. The last rule is also for those that are left.
        let order = self.rules().filter_map(|rule| match rule {
            Rule::Text(options) if !has_any(options) => Some((None, None)),
            Rule::File(mode, other) => Some((Some(mode), other)),
            _ => None,
        });
        let has_last = self.rules().any(|rule| matches!(rule, Rule::Last(..)));
        let at = |number: usize| {
            let count = order.clone().count();
            let mode = order.clone().nth(number.min(count.saturating_sub(1)))?.0;
            match instead {
                Some(instead) if !has_last && number + 1 >= count => Some(instead),
                _ => mode,
            }
        };
        if let (Some(last), Some(instead)) = (&mut last, instead) {
            *last = instead;
        }
        let mut number = 0;
        let mut any = false;
        let mut current = self.rules().find_map(|rule| match rule {
            Rule::Current(mode) => Some(mode),
            _ => None,
        });
        let mut current_without_files = None;
        let each = |part: Part<'w>| match part {
            Part::Word(word) => {
                number += 1;
                let mode = last.filter(|_| number == words).or_else(|| at(number - 1));
                if let Some(mode) = mode {
                    any = true;
                    if word != "-" {
                        f(word, mode);
                    }
                }
            }
            Part::Option(Effect::File(mode), Some(word)) if word != "-" => {
                if mode == Mode::Into {
                    current = None;
                }
                f(word, mode);
            }
            Part::Option(Effect::Current(mode), _) => current = Some(mode),
            Part::Option(Effect::CurrentWithoutFiles(mode), _) => {
                current_without_files = Some(mode);
            }
            Part::Option(..) => {}
        };
        self.walk(arguments, each, |_| {});
        let current = current.or(current_without_files.filter(|_| !any));
        if let Some(mode) = current {
            f(".", mode);
        }
        for (number, (_, other)) in order.clone().enumerate().skip(words) {
            if let (Some(mode), Some(other)) = (at(number), other) {
                f(other, mode);
            }
        }
    }
}
