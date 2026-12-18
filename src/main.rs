#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod fs_tree;

use std::cell::RefCell;
use std::collections::HashSet;
use std::error::Error;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use notify::{RecursiveMode, Watcher};
use slint::{ModelRc, SharedString, Timer, TimerMode, VecModel};

use fs_tree::Row;

slint::include_modules!();

const EMPTY_PALETTE: &str = "{\n  \"version\": \"1.0\",\n  \"blocks\": []\n}\n";

struct State {
    root: PathBuf,
    expanded: HashSet<PathBuf>,
    /// Открытый файл (подсвечен в дереве, его имя показано на холсте)
    selected: Option<PathBuf>,
    /// Последний кликнутый элемент: сюда создаются новые файлы и папки
    active: Option<PathBuf>,
    rows: Vec<Row>,
}

impl State {
    fn target_dir(&self) -> PathBuf {
        match &self.active {
            Some(p) if p.is_dir() => p.clone(),
            Some(p) if p.is_file() => p.parent().unwrap_or(&self.root).to_path_buf(),
            _ => self.root.clone(),
        }
    }
}

/// Папка с палитрами лежит рядом с приложением.
/// В debug-сборке - в папке проекта, в release - рядом с exe.
fn workspace_root() -> PathBuf {
    let base = if cfg!(debug_assertions) {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
    } else {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("."))
    };
    base.join("palettes")
}

/// При первом запуске создаёт демо-структуру. Возвращает true, если создала.
fn ensure_workspace(root: &Path) -> io::Result<bool> {
    if root.exists() {
        return Ok(false);
    }
    let demo: [(&str, &[&str]); 3] = [
        ("FolderName", &["Palette1", "filename"]),
        ("Untitled", &["Untitled-1", "Untitled-2", "Untitled-3", "Untitled-4"]),
        ("Catppuccin", &["Latte", "Frappe"]),
    ];
    for (folder, files) in demo {
        let dir = root.join(folder);
        fs::create_dir_all(&dir)?;
        for file in files {
            fs::write(dir.join(format!("{file}.json")), EMPTY_PALETTE)?;
        }
    }
    Ok(true)
}

/// Свободное имя. numbered_first = true -> "Untitled-1", "Untitled-2"...
/// numbered_first = false -> "Untitled", затем "Untitled-2", "Untitled-3"...
fn unique_path(dir: &Path, base: &str, ext: &str, numbered_first: bool) -> PathBuf {
    if !numbered_first {
        let p = dir.join(format!("{base}{ext}"));
        if !p.exists() {
            return p;
        }
    }
    let start = if numbered_first { 1 } else { 2 };
    (start..)
        .map(|n| dir.join(format!("{base}-{n}{ext}")))
        .find(|p| !p.exists())
        .expect("бесконечный диапазон всегда даёт результат")
}

/// Пересобирает дерево и передаёт его в интерфейс.
fn refresh(win: &MainWindow, st: &mut State) {
    if st.selected.as_ref().is_some_and(|p| !p.exists()) {
        st.selected = None;
    }
    st.rows = fs_tree::flatten(&st.root, &st.expanded);

    let items: Vec<TreeEntry> = st
        .rows
        .iter()
        .map(|r| TreeEntry {
            name: SharedString::from(r.name.as_str()),
            depth: r.depth,
            is_dir: r.is_dir,
            expanded: r.expanded,
            selected: !r.is_dir && st.selected.as_deref() == Some(r.path.as_path()),
        })
        .collect();
    win.set_rows(ModelRc::new(VecModel::from(items)));

    let title = st
        .selected
        .as_ref()
        .and_then(|p| p.file_stem())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    win.set_current_title(SharedString::from(title));
}

fn create(win: &MainWindow, st: &mut State, is_dir: bool) {
    let dir = st.target_dir();
    let path = if is_dir {
        unique_path(&dir, "Untitled", "", false)
    } else {
        unique_path(&dir, "Untitled", ".json", true)
    };
    let result = if is_dir {
        fs::create_dir(&path)
    } else {
        fs::write(&path, EMPTY_PALETTE)
    };
    if let Err(e) = result {
        eprintln!("Не удалось создать {}: {e}", path.display());
        return;
    }
    st.expanded.insert(dir);
    st.active = Some(path.clone());
    if !is_dir {
        st.selected = Some(path);
    }
    refresh(win, st);
}

fn main() -> Result<(), Box<dyn Error>> {
    let root = workspace_root();
    let seeded = ensure_workspace(&root)?;

    // Верхние папки сразу раскрыты
    let expanded: HashSet<PathBuf> = fs::read_dir(&root)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();

    let first_file = root.join("FolderName").join("Palette1.json");
    let selected = (seeded && first_file.exists()).then_some(first_file);

    let state = Rc::new(RefCell::new(State {
        root: root.clone(),
        expanded,
        active: selected.clone(),
        selected,
        rows: Vec::new(),
    }));

    let window = MainWindow::new()?;
    refresh(&window, &mut state.borrow_mut());

    window.on_row_clicked({
        let state = state.clone();
        let weak = window.as_weak();
        move |index| {
            let Some(win) = weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            let (path, is_dir) = match st.rows.get(index as usize) {
                Some(r) => (r.path.clone(), r.is_dir),
                None => return,
            };
            st.active = Some(path.clone());
            if is_dir {
                if !st.expanded.remove(&path) {
                    st.expanded.insert(path);
                }
            } else {
                st.selected = Some(path);
            }
            refresh(&win, &mut st);
        }
    });

    window.on_new_file({
        let state = state.clone();
        let weak = window.as_weak();
        move || {
            if let Some(win) = weak.upgrade() {
                create(&win, &mut state.borrow_mut(), false);
            }
        }
    });

    window.on_new_folder({
        let state = state.clone();
        let weak = window.as_weak();
        move || {
            if let Some(win) = weak.upgrade() {
                create(&win, &mut state.borrow_mut(), true);
            }
        }
    });

    // Слежение за файловой системой. Watcher шлёт сигналы в канал,
    // а таймер раз в 250 мс забирает их в потоке интерфейса (заодно это дебаунс).
    let (tx, rx) = mpsc::channel::<()>();
    let mut _watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if res.is_ok() {
            let _ = tx.send(());
        }
    })?;
    _watcher.watch(&root, RecursiveMode::Recursive)?;

    let _timer = Timer::default();
    _timer.start(TimerMode::Repeated, Duration::from_millis(250), {
        let state = state.clone();
        let weak = window.as_weak();
        move || {
            let mut changed = false;
            while rx.try_recv().is_ok() {
                changed = true;
            }
            if changed {
                if let Some(win) = weak.upgrade() {
                    refresh(&win, &mut state.borrow_mut());
                }
            }
        }
    });


    window.run()?;
    Ok(())
}
