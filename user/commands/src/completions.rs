//! Completions for fish, which `xtask` puts into `/usr`.

use crate::ALL;
use getargs_derive::completions::Shell;
use std::{format, string::String};

/// The name of each command, and the completions for it.
pub fn all() -> impl Iterator<Item = (&'static str, String)> {
    ALL.iter().map(|(command, more)| {
        let name = command.name;
        // None of these takes files.
        let mut text = format!("complete -c {name} -f\n");
        text += &Shell::Fish.render(command);
        for (when, what) in *more {
            let what = what.replace('\\', "\\\\").replace('\'', "\\'");
            text += &format!("complete -c {name} -n '{when}' -a '{what}'\n");
        }
        (name, text)
    })
}
