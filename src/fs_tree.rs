use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Одна видимая строка дерева.
pub struct Row {
    pub path: PathBuf,
    pub name: String,
    pub depth: i32,
    pub is_dir: bool,
    pub expanded: bool,
}

/// Строит плоский список видимых строк. Содержимое свёрнутых папок не читается.
pub fn flatten(root: &Path, expanded: &HashSet<PathBuf>) -> Vec<Row> {
    let mut out = Vec::new();
    walk(root, 0, expanded, &mut out);
    out
}

fn walk(dir: &Path, depth: i32, expanded: &HashSet<PathBuf>, out: &mut Vec<Row>) {
    let Ok(read) = fs::read_dir(dir) else { return };

    let mut dirs: Vec<(String, PathBuf)> = Vec::new();
    let mut files: Vec<(String, PathBuf)> = Vec::new();

    for entry in read.flatten() {
        let path = entry.path();
        let Some(file_name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        if file_name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            dirs.push((file_name, path));
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        {
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or(file_name);
            files.push((stem, path));
        }
    }

    dirs.sort_by_key(|(n, _)| n.to_lowercase());
    files.sort_by_key(|(n, _)| n.to_lowercase());

    for (name, path) in dirs {
        let open = expanded.contains(&path);
        out.push(Row {
            path: path.clone(),
            name,
            depth,
            is_dir: true,
            expanded: open,
        });
        if open {
            walk(&path, depth + 1, expanded, out);
        }
    }

    for (name, path) in files {
        out.push(Row {
            path,
            name,
            depth,
            is_dir: false,
            expanded: false,
        });
    }
}
