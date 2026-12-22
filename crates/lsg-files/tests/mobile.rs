use std::{fs, path::Path};

fn forbidden(text: &str) -> Option<&str> {
    let names = [
        concat!("hard", "_link"),
        concat!("sym", "link"),
        concat!("sym", "link_file"),
        concat!("sym", "link_dir"),
        concat!("create", "Link"),
        concat!("create", "SymbolicLink"),
        concat!("link", "at"),
        concat!("sym", "link", "at"),
        concat!("SYS_", "link"),
        concat!("SYS_", "link", "at"),
        concat!("SYS_", "sym", "link"),
        concat!("SYS_", "sym", "link", "at"),
        concat!("Create", "HardLinkA"),
        concat!("Create", "SymbolicLinkA"),
        concat!("Create", "HardLinkW"),
        concat!("Create", "SymbolicLinkW"),
    ];
    for (i, token) in text.match_indices(concat!("li", "nk")) {
        if !text[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_')
            && (text[i + token.len()..].trim_start().starts_with('(')
                || (text[i..]
                    .split(|c: char| !c.is_alphanumeric() && c != '_')
                    .next()
                    == Some(token)
                    && (text[..i].trim_end().ends_with("::")
                        || text[..i].trim_end().ends_with(".Os."))))
        {
            return Some(token);
        }
    }
    text.split(|c: char| !c.is_alphanumeric() && c != '_')
        .find(|word| names.contains(word))
}

fn scan(dir: &Path, counts: &mut [usize; 2]) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            scan(&path, counts);
            continue;
        }
        let index = match path.extension().and_then(|v| v.to_str()) {
            Some("rs") => 0,
            Some("java") => 1,
            _ => continue,
        };
        counts[index] += 1;
        let text = fs::read_to_string(&path).unwrap();
        if let Some(word) = forbidden(&text) {
            panic!(
                "unsupported filesystem operation {word} in {}",
                path.display()
            );
        }
    }
}

#[test]
fn mobile_sources_do_not_create_filesystem_links() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut counts = [0; 2];
    for dir in ["crates", "android"] {
        scan(&root.join(dir), &mut counts);
    }
    assert!(counts[0] > 0 && counts[1] > 0);
    for example in [
        concat!("std::fs::hard", "_link(a,b)"),
        concat!("Files.create", "Link(a,b)"),
        concat!("Files.create", "SymbolicLink(a,b)"),
        concat!("use libc::li", "nk as alias;"),
        concat!("android.system.Os.li", "nk(a,b)"),
        concat!("libc::SYS_", "link", "at"),
        concat!("use std::os::unix::fs::sym", "link as alias;"),
    ] {
        assert!(forbidden(example).is_some());
    }
}
