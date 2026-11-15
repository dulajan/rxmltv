//! Small helpers shared by the other modules.

use std::path::{Path, PathBuf};

use roxmltree::Node;

use crate::t;

// ---------- XML reading (the equivalent of XElement.Element / .Value) ----------

pub fn is_el(n: &Node, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name
}

/// First direct child element with this name.
pub fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| is_el(c, name))
}

/// All text below the node, concatenated (XElement.Value).
pub fn value(n: Node) -> String {
    n.descendants()
        .filter_map(|d| if d.is_text() { d.text() } else { None })
        .collect()
}

pub fn child_value(n: Node, name: &str) -> Option<String> {
    child(n, name).map(value)
}

// ---------- text ----------

/// The server escapes some text twice, so "&amp;#8222;" and "&amp;ocirc;" survive XML parsing.
pub fn html_decode(s: &str) -> String {
    html_escape::decode_html_entities(s).into_owned()
}

/// Trimmed text, or None when nothing is left.
pub fn blank(s: &str) -> Option<String> {
    let t = s.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

pub fn opt_blank(s: Option<String>) -> Option<String> {
    s.and_then(|s| blank(&s))
}

/// Only the ASCII digits of the input.
pub fn get_numbers(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_digit()).collect()
}

pub fn count_letters(s: &str) -> usize {
    s.chars().filter(|c| c.is_alphabetic()).count()
}

/// Letters and digits only, lower case: a key for "is this the same text?" comparisons.
pub fn key(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

pub fn eq_ignore_case(a: &str, b: &str) -> bool {
    a == b || a.to_lowercase() == b.to_lowercase()
}

// ---------- files ----------

/// "file.xml" + ".miss" -> "file.xml.miss"
pub fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

/// Whether a folder is there, can be made, or something that is not a folder is in the way.
#[derive(Debug, PartialEq, Eq)]
pub enum FolderState {
    Exists,
    /// It does not exist, and nothing is in the way of creating it.
    Missing,
    /// A file (not a folder) has the name of the folder or of one of the folders above it.
    BlockedByFile(PathBuf),
}

pub fn folder_state(path: &Path) -> FolderState {
    if path.is_dir() {
        return FolderState::Exists;
    }
    let mut current = Some(path);
    while let Some(candidate) = current {
        if candidate.exists() {
            // the nearest thing that exists: a folder to create into, or a file in the way
            return if candidate.is_dir() {
                FolderState::Missing
            } else {
                FolderState::BlockedByFile(candidate.to_path_buf())
            };
        }
        current = candidate.parent();
    }
    FolderState::Missing
}

pub fn blocked_message(folder: &Path, file: &Path) -> String {
    t!(
        "Cannot create the folder {folder}: {file} is a file, not a folder.",
        folder = folder.display(),
        file = file.display()
    )
}

/// Makes the folder (and the ones above it), saying plainly what is wrong when that is not possible.
pub fn create_folder(path: &Path) -> Result<(), String> {
    match folder_state(path) {
        FolderState::Exists => Ok(()),
        FolderState::BlockedByFile(file) => Err(blocked_message(path, &file)),
        FolderState::Missing => std::fs::create_dir_all(path)
            .map_err(|e| t!("Cannot create the folder {folder}: {error}", folder = path.display(), error = e)),
    }
}

/// The folder an output file is written into.
pub fn output_folder(output: &str) -> Option<PathBuf> {
    std::path::absolute(expand_home(output)).ok()?.parent().map(Path::to_path_buf)
}

/// The user's home folder.
pub fn home_dir() -> Option<PathBuf> {
    ["HOME", "USERPROFILE"]
        .iter()
        .filter_map(|name| std::env::var_os(name))
        .find(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// A path as typed in the settings: a leading `~` means the home folder.
pub fn expand_home(text: &str) -> PathBuf {
    let text = text.trim();
    if text == "~" {
        return home_dir().unwrap_or_else(|| PathBuf::from(text));
    }
    if let Some(rest) = text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\")) {
        if let Some(home) = home_dir() {
            return home.join(rest);
        }
    }
    PathBuf::from(text)
}

pub fn try_delete(path: &Path) {
    let _ = std::fs::remove_file(path);
}

/// Deletes a file when dropped, so a crash or Ctrl+C never leaves temporary files behind.
pub struct TempGuard(pub PathBuf);

impl Drop for TempGuard {
    fn drop(&mut self) {
        try_delete(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_in_the_way_of_a_folder_is_recognised() {
        let dir = std::env::temp_dir().join(format!("rxmltv-test-{}-folders", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // missing: can be made, including the folders above it
        let missing = dir.join("a").join("b");
        assert_eq!(folder_state(&missing), FolderState::Missing);
        create_folder(&missing).unwrap();
        assert_eq!(folder_state(&missing), FolderState::Exists);

        // a file with the name of the folder
        let file = dir.join("epg");
        std::fs::write(&file, "x").unwrap();
        assert_eq!(folder_state(&file), FolderState::BlockedByFile(file.clone()));
        let error = create_folder(&file).unwrap_err();
        assert!(error.contains("is a file, not a folder"), "{error}");
        assert!(error.contains(file.to_string_lossy().as_ref()));

        // a file with the name of a folder further up
        let below = file.join("sub").join("deeper");
        assert_eq!(folder_state(&below), FolderState::BlockedByFile(file.clone()));
        assert!(create_folder(&below).unwrap_err().contains("is a file"));

        // the folder of an output file
        let folder = output_folder(dir.join("x.xml").to_string_lossy().as_ref()).unwrap();
        assert_eq!(folder, dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_home_folder_is_expanded() {
        if let Some(home) = home_dir() {
            assert_eq!(expand_home("~"), home);
            assert_eq!(expand_home("~/x/y"), home.join("x/y"));
        }
        assert_eq!(expand_home("/a/~b"), PathBuf::from("/a/~b"));
        assert_eq!(expand_home("rel/path"), PathBuf::from("rel/path"));
    }
}
