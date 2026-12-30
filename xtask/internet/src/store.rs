//! KDE's store with one wallpaper, in the way that KDE's programs ask for it: the
//! [Open Collaboration Services](https://www.freedesktop.org/wiki/Specifications/open-collaboration-services/).

/// Where KDE's programs hear about the store.
pub const START: &str = "autoconfig.kde.org";
pub const STORE: &str = "store.kde.org";

/// Returns what kind of thing `path` is, and the thing.
pub fn answer(host: Option<&str>, path: &str) -> Option<(&'static str, Vec<u8>)> {
    let path = path.split('?').next()?;
    let data = match (host?, path) {
        (START, "/ocs/providers.xml") => {
            let text = "<providers><provider><id>https://store.kde.org/ocs/v1.php/</id>\
                <location>https://store.kde.org/ocs/v1.php/</location>\
                <name>A tiny store</name><services><content ocsversion=\"1.6\"/></services>\
                </provider></providers>";
            return Some(("text/xml", text.into()));
        }
        (STORE, "/files/tiny.jpg") => {
            return Some(("image/jpeg", include_bytes!("picture.jpg").into()));
        }
        (STORE, path) => match path.strip_prefix("/ocs/v1.php/")? {
            "config" => {
                "<version>1.6</version><website>store.kde.org</website>\
                <host>store.kde.org</host><contact/><ssl>true</ssl>"
            }
            "content/categories" => {
                "<category><id>1</id><name>KDE Wallpaper (other)</name>\
                <display_name>Wallpapers</display_name></category>"
            }
            "content/data" | "content/data/7" => {
                "<content details=\"full\"><id>7</id><name>Tiny wallpaper</name>\
                <version>1</version><typeid>1</typeid><personid>someone</personid>\
                <created>2026-12-01T00:00:00</created><changed>2026-12-01T00:00:00</changed>\
                <downloads>1</downloads><score>90</score><summary>It's small</summary>\
                <description>It's small</description>\
                <previewpic1>https://store.kde.org/files/tiny.jpg</previewpic1>\
                <smallpreviewpic1>https://store.kde.org/files/tiny.jpg</smallpreviewpic1>\
                <downloadway1>1</downloadway1><downloadtype1></downloadtype1>\
                <downloadname1>tiny.jpg</downloadname1><downloadsize1>8</downloadsize1>\
                <downloadlink1>https://store.kde.org/files/tiny.jpg</downloadlink1></content>"
            }
            "content/download/7/1" => {
                "<content details=\"download\"><downloadway>1</downloadway>\
                <downloadlink>https://store.kde.org/files/tiny.jpg</downloadlink>\
                <mimetype>image/jpeg</mimetype></content>"
            }
            _ => return None,
        },
        _ => return None,
    };
    let text = format!(
        "<?xml version=\"1.0\"?><ocs><meta><status>ok</status><statuscode>100</statuscode>\
         <message></message><totalitems>1</totalitems><itemsperpage>20</itemsperpage></meta>\
         <data>{data}</data></ocs>"
    );
    Some(("text/xml", text.into()))
}
