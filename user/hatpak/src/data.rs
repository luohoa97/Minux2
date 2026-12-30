//! What an installed program saved for the user, and what they let it do. Both stay when the
//! program goes, unless the user wants them gone too.

use crate::files::{Result, list, remove_all};
use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};
use minux_libc::Identity;
use rt::{Endpoint, files::downloads, permissions::Manager, shell::PERMISSIONS, start::capability};

pub struct Data {
    identity: Identity,
    /// Where all programs have theirs.
    place: String,
    /// The names of the directories in there. Usually that's one.
    names: Vec<String>,
}

impl Data {
    /// Nothing if there is nothing to keep.
    pub fn find(home: &str, key: &[u8; 32], program: &str) -> Option<Self> {
        let identity = Identity::signed(key, program);
        let ending = identity.ending();
        let place = format!("{home}/{}", downloads::PLACE.join("/"));
        let all = list(&place).ok()?.into_iter();
        let own = all.filter(|(name, is_directory)| {
            *is_directory && downloads::is_by(name.as_bytes(), ending.as_bytes())
        });
        let names: Vec<_> = own.map(|(name, _)| name).collect();
        (!names.is_empty()).then_some(Self {
            identity,
            place,
            names,
        })
    }

    pub fn for_people(&self) -> String {
        let paths = self.names.iter().map(|name| {
            let place = downloads::PLACE.join("/");
            format!("~/{place}/{name}")
        });
        paths.collect::<Vec<_>>().join(" and ")
    }

    pub fn delete(&self) -> Result<()> {
        // Without a desktop, nobody was ever asked, and nothing keeps answers.
        if let Ok(connection) = capability(PERMISSIONS) {
            let forgotten = Manager(Endpoint(connection)).forget_program(&self.identity.text());
            forgotten.map_err(|_| "what you allowed it isn't forgotten".to_string())?;
        }
        for name in &self.names {
            remove_all(&format!("{}/{name}", self.place))?;
        }
        Ok(())
    }
}
