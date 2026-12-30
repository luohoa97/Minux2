use crate::{
    distro::{Distro, Entry, PRIVATE_KEY, is_read, parse_key},
    layers::{Node, Stack, Tree, clean},
    registry::{Layer, Manifest, Reference, parse_token, token_address},
};
use alloc::{format, string::ToString, vec, vec::Vec};

const KEY: &str = "usr/lib/minux/key";
const SERVICES: &str = "usr/lib/minux/services";
const DEFAULT_SERVICES: &str = "usr/lib/minux/services.default";

fn base() -> Tree<Vec<u8>> {
    let text = |text: &str| Some(text.as_bytes().to_vec());
    let entry = |path: &str, contents| Entry {
        path: path.into(),
        contents,
    };
    let boot = ["kernel", "init", "tests", "a", "a.needs"];
    Distro {
        mode: "weston".into(),
        key: Some([3; 32]),
        signature: Some("signed".into()),
        image: Some("example.com/a:b".into()),
        boot: boot.map(|name| (name.into(), name.into())).into(),
        usr: vec![
            entry("bin", None),
            entry("bin/a", text("a")),
            entry(
                "lib/os-release",
                text("PRETTY_NAME=Minux\nPRETTY_NAME=\"Top/hat 1\"\n"),
            ),
        ],
        rest: vec![entry("etc/hostname", text("x"))],
    }
    .into_tree("services")
}

#[test]
fn survives_the_way_through_an_image() {
    let distro = Distro::from_tree(&base()).unwrap();
    assert_eq!(distro.mode, "weston");
    assert_eq!(distro.name(), "Tophat 1");
    let boot: Vec<_> = distro.boot.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(boot, ["kernel", "init", "tests", "a", "a.needs"]);
    let usr: Vec<_> = distro.usr.iter().map(|entry| entry.path.as_str()).collect();
    assert_eq!(usr, ["bin", "bin/a", "lib", "lib/os-release"]);
    let rest: Vec<_> = distro
        .rest
        .iter()
        .map(|entry| entry.path.as_str())
        .collect();
    assert_eq!(rest, ["etc", "etc/hostname"]);
    assert_eq!(distro.into_tree("services"), base());
}

#[test]
fn refuses_private_keys() {
    let mut tree = base();
    let private = format!("{PRIVATE_KEY}01");
    tree.insert(KEY.into(), Node::File(private.into()));
    let error = Distro::from_tree(&tree).err().unwrap().to_string();
    assert!(error.contains("private"), "{error}");
}

#[test]
fn brings_its_own_services() {
    let with = |path: &str, text: &str| {
        let mut tree = base();
        tree.insert(path.into(), Node::File(text.into()));
        Distro::from_tree(&tree)
    };
    let list = "service names\nprogram names\nframes 64\nkeep answering\n\
        service x\nprogram a\nframes 9\nkeep once\n";
    let distro = with(SERVICES, list).unwrap();
    assert_eq!(distro.boot.last().unwrap().0, "services");
    let tree = distro.into_tree("services");
    assert!(tree.get(SERVICES) == Some(&Node::File(list.into())));

    assert!(with("usr/lib/minux/boot/services", list).is_err());
    // Nothing reads the one to start from.
    assert!(with(DEFAULT_SERVICES, "nonsense").is_ok());
}

#[test]
fn copies_links() {
    let mut tree = base();
    tree.insert("usr/bin/b".into(), Node::Link("../bin/./a".into()));
    tree.insert("usr/bin/c".into(), Node::Link("/usr/bin/b".into()));
    let distro = Distro::from_tree(&tree).unwrap();
    let c = distro
        .usr
        .iter()
        .find(|entry| entry.path == "bin/c")
        .unwrap();
    assert_eq!(c.contents.as_deref(), Some(&b"a"[..]));
    for bad in ["/usr/bin", "nowhere", "d"] {
        tree.insert("usr/bin/d".into(), Node::Link(bad.into()));
        assert!(Distro::from_tree(&tree).is_err());
    }
}

#[test]
fn has_only_three_directories() {
    let mut tree = base();
    tree.insert("tmp".into(), Node::Directory);
    tree.insert("tmp/left".into(), Node::File(Vec::new()));
    tree.insert("home".into(), Node::Directory);
    assert!(Distro::from_tree(&tree).is_ok());
    tree.insert("home/me".into(), Node::File(Vec::new()));
    assert!(Distro::from_tree(&tree).is_err());
    assert!(Distro::from_tree(&Tree::<Vec<u8>>::new()).is_err());
}

#[test]
fn layers_cover_each_other() {
    let mut stack = Stack::default();
    stack.add("usr/bin/a", Node::File(1)).unwrap();
    stack.add("usr/bin/b", Node::File(2)).unwrap();
    stack.add("etc/x/y", Node::File(3)).unwrap();
    stack.next_layer();
    stack.add("etc/x/z", Node::File(4)).unwrap();
    assert!(stack.remove("etc/x/.wh..wh..opq"));
    assert!(stack.remove("usr/bin/.wh.a"));
    stack.add("usr/bin/c", Node::File(5)).unwrap();
    // It was in this layer already, so this is about the one before.
    assert!(stack.remove("usr/bin/.wh.c"));
    stack.add_name("usr/bin/d", "usr/bin/b").unwrap();
    assert!(stack.add_name("usr/bin/e", "usr/bin/a").is_err());
    assert!(stack.add("usr/bin/b/x", Node::File(6)).is_err());
    let tree = stack.finish();
    let files: Vec<_> = tree
        .iter()
        .filter(|(_, node)| **node != Node::Directory)
        .map(|(path, _)| path.as_str())
        .collect();
    assert_eq!(files, ["etc/x/z", "usr/bin/b", "usr/bin/c", "usr/bin/d"]);
    assert_eq!(clean(b"./usr//bin/").unwrap(), "usr/bin");
    assert!(clean(b"usr/../../x").is_err());
}

#[test]
fn reads_only_what_it_needs() {
    for path in ["etc/hostname", "usr/lib/os-release", KEY, SERVICES] {
        assert!(is_read(path), "{path}");
    }
    for path in ["usr/bin/a", "usr/lib/minux/boot/kernel"] {
        assert!(!is_read(path), "{path}");
    }
    assert_eq!(parse_key(&"03".repeat(32)).unwrap(), [3; 32]);
}
#[test]
fn finds_images() {
    let parse = |text: &str| Reference::parse(text);
    let image = parse("ghcr.io/someone/example").unwrap();
    assert_eq!(image.to_string(), "ghcr.io/someone/example:latest");
    assert_eq!(
        image.manifest(),
        "https://ghcr.io/v2/someone/example/manifests/latest"
    );
    let docker = parse("docker.io/minux:1").unwrap();
    assert_eq!(
        docker.blob("x"),
        "https://registry-1.docker.io/v2/library/minux/blobs/x"
    );
    let digest = format!("sha256:{}", "0f".repeat(32));
    let exact = parse(&format!("localhost:5000/a@{digest}")).unwrap();
    assert_eq!(exact.digest(), Some(&*digest));
    assert_eq!(parse(&exact.to_string()), Ok(exact));
    for bad in [
        "example",
        "someone/example",
        "ghcr.io/",
        "ghcr.io/A",
        "ghcr.io/a b",
        "ghcr.io/a:",
        "ghcr.io/../a",
        "ghcr.io:x/a",
        "ghcr.io/a@sha256:12",
        "https://ghcr.io/a",
        "a.b/c?d",
    ] {
        assert!(parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn asks_for_tokens() {
    let header =
        r#"Bearer realm="https://ghcr.io/token",service="ghcr.io",scope="repository:a/b:pull,x y""#;
    let address = "https://ghcr.io/token?service=ghcr.io&scope=repository:a/b:pull,x%20y";
    assert_eq!(token_address(header).as_deref(), Some(address));
    assert_eq!(token_address(&header.replace("https", "http")), None);
    assert_eq!(token_address("Basic realm=\"x\""), None);
    assert_eq!(parse_token(br#"{"token":"abc"}"#).as_deref(), Some("abc"));
    assert_eq!(
        parse_token(br#"{"access_token":"abc"}"#).as_deref(),
        Some("abc")
    );
    assert_eq!(parse_token(br#"{"token":"a\r\nb"}"#), None);
}

#[test]
fn reads_manifests() {
    let digest = format!("sha256:{}", "0f".repeat(32));
    let layer = |kind: &str| {
        format!(r#"{{"layers":[{{"mediaType":"x+{kind}","digest":"{digest}","size":5}}]}}"#)
    };
    let layers = Manifest::Layers(vec![Layer {
        digest: digest.clone(),
        size: 5,
    }]);
    assert_eq!(Manifest::parse(layer("gzip").as_bytes()), Ok(layers));
    assert!(
        Manifest::parse(layer("zstd").as_bytes())
            .unwrap_err()
            .contains("zstd")
    );
    let index = |kind: &str| {
        format!(
            r#"{{"manifests":[{{"digest":"x","platform":{{"architecture":"arm64"}}}},
            {{"digest":"{digest}","platform":{{"architecture":"{kind}"}}}}]}}"#
        )
    };
    let found = Manifest::Elsewhere(digest.clone());
    assert_eq!(Manifest::parse(index("amd64").as_bytes()), Ok(found));
    assert!(Manifest::parse(index("riscv64").as_bytes()).is_err());
    for bad in [
        "",
        "{}",
        r#"{"layers":[]}"#,
        r#"{"layers":[{"digest":"sha256:../x","size":1}]}"#,
    ] {
        assert!(Manifest::parse(bad.as_bytes()).is_err());
    }
}
