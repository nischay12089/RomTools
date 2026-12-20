mod detect;
mod ops;

use detect::{chunk_base, human, sniff, Kind};
use romtools_core::progress::Progress;
use romtools_core::project::{Project, Workspace};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel, Weak};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

slint::include_modules!();

const LOG_CAP: usize = 5000;
/// Primary actions on bigger inputs open the dialog so the job is a deliberate step (simplify.md §4).
const INSTANT_MAX: u64 = 1 << 30;

fn platform() -> &'static str {
    if cfg!(target_os = "android") {
        "Android"
    } else if cfg!(windows) {
        "Windows"
    } else {
        "Linux"
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Section {
    Input,
    Unpacked,
    Output,
}

struct Entry {
    path: PathBuf,
    kind: Kind,
    section: Section,
}

struct Sheet {
    op: &'static str,
    inputs: Vec<PathBuf>,
    input: usize,
    fields: Vec<String>,
    choice: usize,
    checks: Vec<(String, PathBuf, bool)>,
    note: String,
}

#[derive(Default)]
struct St {
    ws: Option<Workspace>,
    prj: Option<Project>,
    rows: Vec<Option<Entry>>, // parallel to AppState.files; None = heading / empty line
    selected: Option<usize>,
    sheet: Option<Sheet>,
    last: Option<(&'static str, ops::Ctx)>,
    result: Option<PathBuf>,
    #[cfg(target_os = "android")]
    app: Option<slint::android::AndroidApp>,
}

type Shared = Rc<RefCell<St>>;

fn vec_model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

fn op_row(o: &ops::OpDef) -> OpRow {
    let reason = ops::reason(o);
    OpRow { id: o.id.into(), title: o.button.into(), desc: o.desc.into(), enabled: reason.is_empty(), reason: reason.into() }
}

/// Tools page / Settings rows use the list title (unique names).
fn list_row(o: &ops::OpDef) -> OpRow {
    OpRow { title: ops::list_title(o).into(), ..op_row(o) }
}

fn name_of(p: &Path) -> String {
    ops::file_name(p)
}

// ---------- projects folder ----------

fn desktop_conf() -> PathBuf {
    exe_dir().join("romtools-gui.conf")
}
fn exe_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_else(|| ".".into())
}
/// Default projects folder: the RomTools folder in Documents (copy.md §10).
fn default_root() -> PathBuf {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from);
    home.map(|h| h.join("Documents").join("RomTools")).unwrap_or_else(|| exe_dir().join("RomTools"))
}

fn open_workspace(ui: &AppWindow, st: &Shared, root: PathBuf) -> bool {
    let s = ui.global::<AppState>();
    let ok = match Workspace::open(&root) {
        Ok(ws) => {
            s.set_workspace_path(root.display().to_string().into());
            let last = ws.last().ok().flatten();
            let mut b = st.borrow_mut();
            b.prj = last;
            b.ws = Some(ws);
            b.selected = None;
            drop(b);
            s.set_notice(SharedString::new());
            true
        }
        Err(_) => {
            s.set_notice("RomTools can't write to this folder. Pick another one.".into());
            false
        }
    };
    refresh(ui, st);
    ok
}

// ---------- Files ----------

fn files_in(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
    v.sort();
    v
}

/// List rows for one folder, with transfer lists and chunk .1..N folded into their parent row.
fn file_rows(dir: &Path, section: Section) -> Vec<(FileItem, Entry)> {
    let files = files_in(dir);
    let mut out = Vec::new();
    for p in &files {
        let name = name_of(p);
        let kind = sniff(p);
        let mut shown = name.clone();
        match kind {
            Kind::TransferList => {
                let base = name.trim_end_matches(".transfer.list");
                if files.iter().any(|f| {
                    let n = name_of(f);
                    n == format!("{base}.new.dat.br") || n == format!("{base}.new.dat")
                }) {
                    continue;
                }
            }
            Kind::Chunk => {
                if !name.ends_with(".0") {
                    continue;
                }
                let base = chunk_base(&name).unwrap_or_default();
                let n = files.iter().filter(|f| chunk_base(&name_of(f)) == Some(base)).count();
                shown = format!("{} ({n} chunks)", base.split('.').next().unwrap_or(base));
            }
            Kind::DatBr => {
                if ops::transfer_list_for(p).is_file() {
                    shown = format!("{} ({} + list)", name.split('.').next().unwrap_or(&name), kind.short(&name));
                }
            }
            _ => {}
        }
        let size = human(std::fs::metadata(p).map(|m| m.len()).unwrap_or(0));
        out.push((
            FileItem { row: 1, name: shown.into(), kind: kind.short(&name).into(), size: size.into() },
            Entry { path: p.clone(), kind, section },
        ));
    }
    out
}

fn folder_row(p: PathBuf, kind: Kind) -> (FileItem, Entry) {
    let n = std::fs::read_dir(&p).map(|d| d.count()).unwrap_or(0);
    let name = name_of(&p);
    (
        FileItem { row: 1, name: name.clone().into(), kind: kind.short(&name).into(), size: format!("{n} items").into() },
        Entry { path: p, kind, section: Section::Unpacked },
    )
}

fn refresh(ui: &AppWindow, st: &Shared) {
    let s = ui.global::<AppState>();
    let mut b = st.borrow_mut();
    let names = b.ws.as_ref().and_then(|w| w.list().ok()).unwrap_or_default();
    let idx = b.prj.as_ref().and_then(|p| names.iter().position(|n| *n == p.name)).map_or(-1, |i| i as i32);
    s.set_projects(vec_model(names.iter().map(SharedString::from).collect()));
    s.set_project_index(idx);
    s.set_project_name(b.prj.as_ref().map(|p| p.name.clone()).unwrap_or_default().into());

    let mut items = Vec::new();
    let mut rows = Vec::new();
    let mut input_count = 0;
    let files = |n: usize| if n == 1 { "1 file".to_string() } else { format!("{n} files") };
    if let Some(prj) = b.prj.clone() {
        let input = file_rows(&prj.input(), Section::Input);
        input_count = input.len();
        let mut dirs: Vec<(FileItem, Entry)> =
            prj.extracted_partitions().unwrap_or_default().into_iter().map(|n| folder_row(prj.dir.join(n), Kind::PartDir)).collect();
        let mut boots: Vec<PathBuf> = std::fs::read_dir(prj.dir.join("boot"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.join(romtools_core::bootimg::INFO_FILE).is_file())
            .collect();
        boots.sort();
        dirs.extend(boots.into_iter().map(|p| folder_row(p, Kind::BootDir)));
        let output = file_rows(&prj.output(), Section::Output);

        let facts = format!("{} in Input · {} unpacked · {} in Output", files(input.len()), dirs.len(), output.len());
        s.set_project_facts(facts.into());
        s.set_project_path(prj.dir.display().to_string().into());
        let mut section = |title: &str, count: String, empty: &str, list: Vec<(FileItem, Entry)>| {
            items.push(FileItem { row: 0, name: title.into(), kind: count.into(), ..Default::default() });
            rows.push(None);
            if list.is_empty() {
                items.push(FileItem { row: 2, name: empty.into(), ..Default::default() });
                rows.push(None);
            }
            for (item, e) in list {
                items.push(item);
                rows.push(Some(e));
            }
        };
        section("Input", files(input.len()), "Copy firmware files here: an OTA zip, payload.bin, super.img or partition images.", input);
        section("Unpacked folders", dirs.len().to_string(), "Folders appear here after you unpack a partition or boot image.", dirs);
        section("Output", files(output.len()), "Repacked and converted files appear here.", output);
    }
    let prev = b.selected.and_then(|i| b.rows.get(i)).and_then(|r| r.as_ref()).map(|e| e.path.clone());
    b.rows = rows;
    b.selected = prev.and_then(|p| b.rows.iter().position(|r| r.as_ref().is_some_and(|e| e.path == p)));
    let sel = b.selected;
    drop(b);
    s.set_input_count(input_count as i32);
    s.set_files(vec_model(items));
    s.set_selected(sel.map_or(-1, |i| i as i32));
    select(ui, st, sel);
}

fn select(ui: &AppWindow, st: &Shared, i: Option<usize>) {
    let s = ui.global::<AppState>();
    let mut b = st.borrow_mut();
    b.selected = i.filter(|&i| b.rows.get(i).is_some_and(Option::is_some));
    let Some(e) = b.selected.and_then(|i| b.rows[i].as_ref()) else {
        s.set_selected(-1);
        return;
    };
    let name = name_of(&e.path);
    let is_dir = e.path.is_dir();
    let size = if is_dir {
        format!("{} items", std::fs::read_dir(&e.path).map(|d| d.count()).unwrap_or(0))
    } else {
        human(std::fs::metadata(&e.path).map(|m| m.len()).unwrap_or(0))
    };
    let place = match e.section {
        Section::Input => "in Input",
        Section::Output => "in Output",
        Section::Unpacked => "in the project",
    };
    s.set_sel_name(name.clone().into());
    s.set_sel_type(e.kind.long(&name).into());
    s.set_sel_facts(format!("{size} · {place}").into());
    s.set_sel_note(e.kind.note(&name).into());
    s.set_sel_path(e.path.display().to_string().into());
    s.set_sel_info(detect::file_info(&e.path, e.kind).into());
    s.set_sel_unknown(e.kind == Kind::Unknown);
    let output = e.section == Section::Output;
    s.set_sel_output(output);

    let (primary, mut more) = ops::actions(e.kind, &name);
    // Output rows: Show in folder is primary; every operation moves under More actions.
    if output {
        if let Some(p) = primary {
            more.insert(0, p);
        }
    }
    match primary.filter(|_| !output).and_then(ops::find) {
        Some(o) => {
            s.set_has_primary(true);
            s.set_primary(op_row(o));
        }
        None => s.set_has_primary(false),
    }
    let rows: Vec<OpRow> = more.into_iter().filter_map(ops::find).map(op_row).collect();
    s.set_more_ops(vec_model(rows.iter().filter(|r| r.enabled).cloned().collect()));
    s.set_na_ops(vec_model(rows.into_iter().filter(|r| !r.enabled).collect()));
}

// ---------- operation dialog ----------

/// Builds the dialog state for `id`. Returns false when there is no project.
fn prepare_sheet(ui: &AppWindow, st: &Shared, id: &str) -> bool {
    let s = ui.global::<AppState>();
    let Some(def) = ops::find(id) else { return false };
    let mut b = st.borrow_mut();
    let Some(prj) = b.prj.clone() else {
        s.set_notice("Create or open a project first.".into());
        return false;
    };
    let selected = b.selected.and_then(|i| b.rows[i].as_ref()).map(|e| e.path.clone());
    let has_input = ops::accepts(id, Kind::Unknown, "").is_some();
    let inputs: Vec<PathBuf> = if has_input {
        b.rows.iter().flatten().filter(|e| ops::accepts(id, e.kind, &name_of(&e.path)) == Some(true)).map(|e| e.path.clone()).collect()
    } else {
        vec![]
    };
    let input = selected.as_ref().and_then(|p| inputs.iter().position(|x| x == p)).unwrap_or(0);
    let title_name = inputs.get(input).map(|p| ops::stem(p)).unwrap_or_default();
    b.sheet = Some(Sheet { op: def.id, inputs, input, fields: vec![], choice: 0, checks: vec![], note: String::new() });
    let shown: Vec<SharedString> = b.sheet.as_ref().unwrap().inputs.iter().map(|p| short_path(&prj, p).into()).collect();
    drop(b);
    s.set_sheet_title(def.dialog.replace("{name}", &title_name).into());
    s.set_sheet_button(def.button.into());
    s.set_sheet_has_input(has_input);
    s.set_sheet_inputs(vec_model(shown));
    s.set_sheet_input_index(input as i32);
    s.set_sheet_choice(0);
    load_sheet_options(ui, st);
    true
}

fn open_sheet(ui: &AppWindow, st: &Shared, id: &str) {
    if prepare_sheet(ui, st, id) {
        ui.global::<AppState>().set_sheet_open(true);
    }
}

/// "miui_alioth › Input › boot.img"
fn short_path(prj: &Project, p: &Path) -> String {
    let rel = p.strip_prefix(&prj.dir).unwrap_or(p);
    rel.components()
        .map(|c| match c.as_os_str().to_str() {
            Some("input") => "Input".to_string(),
            Some("output") => "Output".to_string(),
            _ => c.as_os_str().to_string_lossy().into_owned(),
        })
        .collect::<Vec<_>>()
        .join(" › ")
}

fn load_sheet_options(ui: &AppWindow, st: &Shared) {
    let s = ui.global::<AppState>();
    let mut b = st.borrow_mut();
    let Some(prj) = b.prj.clone() else { return };
    let Some(sh) = b.sheet.as_mut() else { return };
    let input = sh.inputs.get(sh.input).cloned();
    let spec = ops::sheet(sh.op, &prj, input.as_deref());
    sh.fields = spec.fields.iter().map(|f| f.value.clone()).collect();
    sh.checks = spec.checks.iter().map(|c| (c.0.clone(), c.2.clone(), c.3)).collect();
    sh.note = spec.note.clone();
    s.set_sheet_fields(vec_model(
        spec.fields.iter().map(|f| Field { label: f.label.into(), value: f.value.clone().into(), hint: f.hint.into(), advanced: f.advanced }).collect(),
    ));
    s.set_sheet_has_advanced(spec.fields.iter().any(|f| f.advanced));
    s.set_sheet_choice_label(spec.choice_label.into());
    s.set_sheet_choices(vec_model(spec.choices.iter().map(|c| SharedString::from(*c)).collect()));
    s.set_sheet_checks_label(spec.checks_label.into());
    s.set_sheet_checks(vec_model(spec.checks.iter().map(|c| CheckItem { name: c.0.clone().into(), size: human(c.1).into(), checked: c.3 }).collect()));
    s.set_sheet_off_option(spec.off_option.into());
    drop(b);
    update_preflight(ui, st);
}

fn ctx(b: &St) -> Option<(&'static str, ops::Ctx)> {
    let sh = b.sheet.as_ref()?;
    Some((
        sh.op,
        ops::Ctx { prj: b.prj.clone()?, input: sh.inputs.get(sh.input).cloned(), fields: sh.fields.clone(), choice: sh.choice, checks: sh.checks.clone() },
    ))
}

fn update_preflight(ui: &AppWindow, st: &Shared) {
    let s = ui.global::<AppState>();
    let b = st.borrow();
    let Some((id, c)) = ctx(&b) else { return };
    let dest = ops::dest(id, &c.prj, c.input.as_deref(), &c.fields);
    s.set_sheet_dest(ops::dest_line(&c.prj, &dest).into());
    s.set_sheet_dest_full(dest.display().to_string().into());
    let note = b.sheet.as_ref().map(|x| x.note.clone()).unwrap_or_default();
    let (msg, ok) = if !note.is_empty() {
        (note, false)
    } else if s.get_sheet_has_input() && c.input.is_none() {
        ("Select a file first.".to_string(), false)
    } else {
        (String::new(), true)
    };
    s.set_sheet_preflight(msg.into());
    s.set_sheet_can_run(ok);
}

// ---------- worker ----------

struct Runner {
    cancel: Arc<AtomicBool>,
}

fn post(weak: &Weak<AppWindow>, f: impl FnOnce(&AppWindow) + Send + 'static) {
    let w = weak.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(ui) = w.upgrade() {
            f(&ui);
        }
    });
}

/// "13 s", "2 min", "1 h 5 min"
fn took(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{} min", (s + 30) / 60),
        _ => format!("{} h {} min", s / 3600, s / 60 % 60),
    }
}

fn clock(d: Duration) -> String {
    let s = d.as_secs();
    format!("{:02}:{:02}", s / 60, s % 60)
}

fn push_log(ui: &AppWindow, l: LogLine) {
    let m = ui.global::<AppState>().get_log();
    if let Some(v) = m.as_any().downcast_ref::<VecModel<LogLine>>() {
        v.push(l);
        if v.row_count() > LOG_CAP {
            v.remove(0);
        }
    }
}

struct UiProgress {
    weak: Weak<AppWindow>,
    cancel: Arc<AtomicBool>,
    start: Instant,
    last: Option<Instant>,
    bytes: bool,
    parts: bool,
    verb: &'static str,
    item: String,
}

impl Progress for UiProgress {
    fn step(&mut self, label: &str, done: u64, total: u64) -> bool {
        let now = Instant::now();
        // throttle UI updates to <= 20/s
        if self.last.is_none_or(|l| now - l >= Duration::from_millis(50)) || done >= total {
            self.last = Some(now);
            let el = (now - self.start).as_secs_f64().max(0.001);
            let frac = if total > 0 { (done as f64 / total as f64).min(1.0) as f32 } else { 0.0 };
            let item = if self.parts && !label.is_empty() { label.to_string() } else { self.item.clone() };
            let lead = format!("{} {item}", self.verb);
            let text = if !self.bytes {
                format!("{done} of {total} files · {}", took(Duration::from_secs_f64(el)))
            } else if total > 0 {
                let rate = done as f64 / el;
                let left = if rate > 0.0 { (total - done.min(total)) as f64 / rate } else { 0.0 };
                format!("{} of {} · {}/s · {} left", human(done), human(total), human(rate as u64), took(Duration::from_secs_f64(left)))
            } else {
                format!("{} · {}", human(done), took(Duration::from_secs_f64(el)))
            };
            post(&self.weak, move |ui| {
                let s = ui.global::<AppState>();
                s.set_status_lead(lead.into());
                s.set_status_text(text.into());
                s.set_progress(frac);
            });
        }
        !self.cancel.load(Relaxed)
    }
}

fn run_ctx(ui: &AppWindow, st: &Shared, runner: &Runner, id: &'static str, c: ops::Ctx) {
    let s = ui.global::<AppState>();
    if s.get_running() {
        return;
    }
    let o = ops::find(id).unwrap();
    let input = c.input.clone();
    let prj = c.prj.clone();
    let plan = match ops::plan(id, c.clone()) {
        Ok(p) => p,
        Err(e) => {
            if s.get_sheet_open() {
                s.set_sheet_preflight(e.into());
                s.set_sheet_can_run(false);
            } else {
                s.set_status(3);
                s.set_status_lead("Failed".into());
                s.set_status_text(e.into());
            }
            return;
        }
    };
    {
        let mut b = st.borrow_mut();
        b.last = Some((id, c));
        b.result = Some(plan.dest.clone());
    }
    let item = input.as_deref().map(ops::stem).unwrap_or_else(|| "files".into());
    let title = o.dialog.replace("{name}", &item);
    s.set_sheet_open(false);
    s.set_running(true);
    s.set_status(1);
    s.set_progress(0.0);
    s.set_status_lead(format!("Starting {}…", title.to_lowercase()).into());
    s.set_status_text(SharedString::new());
    let folder = if plan.dest.starts_with(prj.output()) { "Output" } else { "Input" };
    s.set_cancel_title(format!("Stop {}?", title.to_lowercase()).into());
    s.set_cancel_body(if ops::multi_image(id) {
        format!("Files that already finished stay. One half-written image may be left in {folder}. Your input files are not touched.")
    } else {
        "Files that already finished stay. The file being written is deleted. Your input files are not touched.".into()
    }.into());
    runner.cancel.store(false, Relaxed);

    let weak = ui.as_weak();
    let cancel = runner.cancel.clone();
    let start = Instant::now();
    let multi = ops::multi_image(id);
    std::thread::spawn(move || {
        let lines: Arc<Mutex<Vec<String>>> = Arc::default();
        let log = {
            let (weak, lines) = (weak.clone(), lines.clone());
            move |level: &str, msg: String| {
                let el = start.elapsed();
                lines.lock().unwrap().push(format!("{} {level:<5} {msg}", clock(el)));
                // timestamps only once a job has run for a minute
                let time = if el.as_secs() >= 60 { clock(el) } else { String::new() };
                let l = LogLine { time: time.into(), level: level.into(), msg: msg.into() };
                post(&weak, move |ui| push_log(ui, l));
            }
        };
        log("INFO", title.clone());
        let mut prog = UiProgress { weak: weak.clone(), cancel, start, last: None, bytes: plan.bytes, parts: plan.parts, verb: o.verb, item };
        let r = (plan.job)(&mut prog, &log);
        let t = took(start.elapsed());
        let (status, lead, text) = match r {
            Ok(msg) => {
                log("INFO", msg.clone());
                (2, format!("Done in {t}"), msg)
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {
                let msg = if multi {
                    format!("Finished files were kept. One half-written image may be left in {folder}.")
                } else {
                    "Finished files were kept and the half-written file was deleted.".to_string()
                };
                log("WARN", format!("Stopped. {msg}"));
                (4, format!("Stopped after {t}"), msg)
            }
            Err(e) => {
                log("ERROR", e.to_string());
                (3, "Failed".to_string(), ops::headline(id, &e, input.as_deref()))
            }
        };
        let logs = prj.dir.join("logs");
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        if std::fs::create_dir_all(&logs).is_ok() {
            let _ = std::fs::write(logs.join(format!("{secs}_{id}.log")), lines.lock().unwrap().join("\n") + "\n");
        }
        post(&weak, move |ui| {
            let s = ui.global::<AppState>();
            s.set_running(false);
            s.set_status(status);
            s.set_status_lead(lead.into());
            s.set_status_text(text.into());
            s.set_progress(if status == 2 { 1.0 } else { s.get_progress() });
            if status == 3 {
                s.set_log_open(true);
            }
            s.invoke_refresh();
        });
    });
}

fn run_sheet(ui: &AppWindow, st: &Shared, runner: &Runner) {
    let c = ctx(&st.borrow());
    if let Some((id, c)) = c {
        run_ctx(ui, st, runner, id, c);
    }
}

/// System file picker without a dialog crate: Windows Forms via PowerShell, zenity on Linux.
/// Returns newline-separated paths, or "" when cancelled / unavailable.
fn pick_files() -> String {
    let out = if cfg!(windows) {
        let script = "Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.OpenFileDialog; \
            $d.Title = 'Add firmware files'; $d.Multiselect = $true; if ($d.ShowDialog() -eq 'OK') { $d.FileNames -join \"`n\" }";
        let mut c = std::process::Command::new("powershell");
        c.args(["-NoProfile", "-STA", "-Command", script]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        c.output()
    } else {
        std::process::Command::new("zenity").args(["--file-selection", "--multiple", "--separator=\n", "--title=Add firmware files"]).output()
    };
    out.ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

fn open_path(ui: &AppWindow, p: &Path) {
    if cfg!(target_os = "android") {
        ui.global::<AppState>().set_notice(format!("{}", p.display()).into());
        return;
    }
    let _ = std::fs::create_dir_all(p);
    let prog = if cfg!(windows) { "explorer" } else { "xdg-open" };
    if std::process::Command::new(prog).arg(p).spawn().is_err() {
        ui.global::<AppState>().set_notice(format!("{}", p.display()).into());
    }
}

// ---------- Android storage ----------

#[cfg(target_os = "android")]
const SHARED_ROOT: &str = "/storage/emulated/0/RomTools";

/// All files access granted <=> we can write in shared storage.
#[cfg(target_os = "android")]
fn can_write(dir: &Path) -> bool {
    let probe = dir.join(".romtools_probe");
    std::fs::create_dir_all(dir).is_ok() && std::fs::write(&probe, b"").is_ok() && std::fs::remove_file(&probe).is_ok()
}

#[cfg(target_os = "android")]
fn app_storage_marker(app: &slint::android::AndroidApp) -> Option<PathBuf> {
    app.internal_data_path().map(|p| p.join("use_app_storage"))
}

/// Opens Settings › "All files access" for this app (ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION).
#[cfg(target_os = "android")]
fn open_all_files_settings(app: &slint::android::AndroidApp) -> Result<(), String> {
    use jni::objects::{JObject, JValue};
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr() as *mut jni::sys::JavaVM) }.map_err(|e| e.to_string())?;
    let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;
    let activity = unsafe { JObject::from_raw(app.activity_as_ptr() as jni::sys::jobject) };
    let r = (|| -> jni::errors::Result<()> {
        let action = env.new_string("android.settings.MANAGE_APP_ALL_FILES_ACCESS_PERMISSION")?;
        let pkg = env.call_method(&activity, "getPackageName", "()Ljava/lang/String;", &[])?.l()?;
        let pkg: String = env.get_string(&pkg.into())?.into();
        let uri_s = env.new_string(format!("package:{pkg}"))?;
        let uri = env.call_static_method("android/net/Uri", "parse", "(Ljava/lang/String;)Landroid/net/Uri;", &[JValue::Object(&uri_s)])?.l()?;
        let intent = env.new_object("android/content/Intent", "(Ljava/lang/String;Landroid/net/Uri;)V", &[JValue::Object(&action), JValue::Object(&uri)])?;
        env.call_method(&activity, "startActivity", "(Landroid/content/Intent;)V", &[JValue::Object(&intent)])?;
        Ok(())
    })();
    if r.is_err() {
        let _ = env.exception_clear();
    }
    r.map_err(|e| e.to_string())
}

/// Picks shared storage when granted, app storage when chosen, else shows the storage screen.
#[cfg(target_os = "android")]
fn android_storage(ui: &AppWindow, st: &Shared) {
    let s = ui.global::<AppState>();
    let Some(app) = st.borrow().app.clone() else { return };
    let shared = PathBuf::from(SHARED_ROOT);
    if can_write(&shared) {
        if s.get_screen() != 0 || s.get_app_storage() || st.borrow().ws.is_none() {
            s.set_screen(0);
            s.set_app_storage(false);
            open_workspace(ui, st, shared);
        }
    } else if app_storage_marker(&app).is_some_and(|m| m.exists()) {
        if st.borrow().ws.is_none() {
            s.set_screen(0);
            s.set_app_storage(true);
            if let Some(root) = app.external_data_path().map(|p| p.join("RomTools")) {
                open_workspace(ui, st, root);
            }
        }
    } else {
        s.set_screen(1);
    }
}

// ---------- entry ----------

fn build(ui: &AppWindow, st: Shared) {
    let s = ui.global::<AppState>();
    s.set_platform(platform().into());
    s.set_platform_word(ops::platform_word().into());
    ui.global::<Theme>().set_touch(cfg!(target_os = "android"));
    let groups: Vec<ToolGroup> = ops::GROUPS
        .iter()
        .enumerate()
        .map(|(i, (title, sub))| {
            let rows: Vec<OpRow> = ops::OPS.iter().filter(|o| o.group == i as i32 + 1).map(list_row).collect();
            ToolGroup {
                title: (*title).into(),
                subtitle: (*sub).into(),
                ops: vec_model(rows.iter().filter(|r| r.enabled).cloned().collect()),
                na: vec_model(rows.into_iter().filter(|r| !r.enabled).collect()),
            }
        })
        .collect();
    s.set_tool_groups(vec_model(groups));
    s.set_all_ops(vec_model(
        ops::OPS
            .iter()
            .filter(|o| o.req != ops::Req::None)
            .map(|o| OpRow { reason: ops::long_reason(o).into(), ..list_row(o) })
            .collect(),
    ));
    s.set_log(vec_model(Vec::<LogLine>::new()));
    let runner = Rc::new(Runner { cancel: Arc::new(AtomicBool::new(false)) });

    macro_rules! cb {
        ($on:ident, |$ui:ident, $st:ident $(, $a:ident : $t:ty)*| $body:block) => {{
            let w = ui.as_weak();
            let st = st.clone();
            s.$on(move |$($a: $t),*| {
                let Some($ui) = w.upgrade() else { return };
                let $st = &st;
                $body
            });
        }};
    }

    cb!(on_navigate, |ui, _st, page: i32| { ui.global::<AppState>().set_page(page); });
    cb!(on_refresh, |ui, st| { refresh(&ui, st); });
    cb!(on_select_file, |ui, st, i: i32| { select(&ui, st, usize::try_from(i).ok()); });
    cb!(on_pick_project, |ui, st, i: i32| {
        let r = {
            let b = st.borrow();
            b.ws.clone().and_then(|ws| ws.list().ok().and_then(|n| n.get(i as usize).cloned()).map(|n| ws.open_project(&n)))
        };
        if let Some(Ok(p)) = r {
            let mut b = st.borrow_mut();
            b.prj = Some(p);
            b.selected = None;
        }
        refresh(&ui, st);
    });
    cb!(on_create_project, |ui, st, name: SharedString| {
        let s = ui.global::<AppState>();
        let name = name.trim().to_string();
        let r = st.borrow().ws.as_ref().map(|ws| ws.create(&name));
        match r {
            Some(Ok(p)) => {
                let mut b = st.borrow_mut();
                b.prj = Some(p);
                b.selected = None;
                drop(b);
                s.set_dialog_error(SharedString::new());
                s.set_new_project_open(false);
                s.set_page(0);
                refresh(&ui, st);
            }
            Some(Err(e)) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                s.set_dialog_error(format!("A project called {name} already exists. Pick another name.").into())
            }
            Some(Err(_)) => s.set_dialog_error("Use only letters, numbers, - and _ in the name.".into()),
            None => s.set_dialog_error("Choose a projects folder in Settings first.".into()),
        }
    });
    cb!(on_delete_project, |ui, st, name: SharedString| {
        let s = ui.global::<AppState>();
        let r = st.borrow().ws.as_ref().map(|ws| ws.delete(&name));
        match r {
            Some(Ok(())) => {
                let mut b = st.borrow_mut();
                b.prj = None;
                b.selected = None;
                drop(b);
                s.set_dialog_error(SharedString::new());
                s.set_delete_project_open(false);
                s.set_notice(format!("Deleted {name}.").into());
                refresh(&ui, st);
            }
            Some(Err(_)) => s.set_dialog_error(format!("Couldn't delete {name}. Close any program that has its files open, then try again.").into()),
            None => {}
        }
    });
    cb!(on_open_folder, |ui, st, which: SharedString| {
        let b = st.borrow();
        let p = match (which.as_str(), &b.prj) {
            ("input", Some(p)) => Some(p.input()),
            ("project", Some(p)) => Some(p.dir.clone()),
            ("logs", Some(p)) => Some(p.dir.join("logs")),
            ("result", _) => b.result.as_ref().map(|r| if r.is_dir() { r.clone() } else { r.parent().unwrap_or(r).to_path_buf() }),
            ("selected", _) => b
                .selected
                .and_then(|i| b.rows[i].as_ref())
                .map(|e| if e.path.is_dir() { e.path.clone() } else { e.path.parent().unwrap_or(&e.path).to_path_buf() }),
            _ => None,
        };
        drop(b);
        if let Some(p) = p {
            open_path(&ui, &p);
        }
    });
    cb!(on_select_result, |ui, st| {
        let target = st.borrow().result.clone();
        let i = target.and_then(|t| st.borrow().rows.iter().position(|r| r.as_ref().is_some_and(|e| e.path == t)));
        if let Some(i) = i {
            let s = ui.global::<AppState>();
            s.set_page(0);
            s.set_selected(i as i32);
            select(&ui, st, Some(i));
        }
    });
    cb!(on_open_op, |ui, st, id: SharedString| { open_sheet(&ui, st, &id); });
    {
        let runner = runner.clone();
        cb!(on_primary_action, |ui, st| {
            let s = ui.global::<AppState>();
            let id = s.get_primary().id;
            let Some(def) = ops::find(&id) else { return };
            let small = st
                .borrow()
                .selected
                .and_then(|i| st.borrow().rows[i].as_ref().map(|e| std::fs::metadata(&e.path).map_or(0, |m| m.len())))
                .is_some_and(|n| n < INSTANT_MAX);
            if ops::instant(def.id) && small {
                if prepare_sheet(&ui, st, def.id) {
                    run_sheet(&ui, st, &runner);
                }
            } else {
                open_sheet(&ui, st, def.id);
            }
        });
    }
    cb!(on_sheet_input_changed, |ui, st, i: i32| {
        if let Some(sh) = st.borrow_mut().sheet.as_mut() {
            sh.input = i.max(0) as usize;
        }
        load_sheet_options(&ui, st);
    });
    cb!(on_field_edited, |ui, st, i: i32, v: SharedString| {
        if let Some(f) = st.borrow_mut().sheet.as_mut().and_then(|sh| sh.fields.get_mut(i as usize)) {
            *f = v.to_string();
        }
        update_preflight(&ui, st);
    });
    cb!(on_check_toggled, |ui, st, i: i32, on: bool| {
        if let Some(c) = st.borrow_mut().sheet.as_mut().and_then(|sh| sh.checks.get_mut(i as usize)) {
            c.2 = on;
        }
        update_preflight(&ui, st);
    });
    cb!(on_check_all, |ui, st, on: bool| {
        if let Some(sh) = st.borrow_mut().sheet.as_mut() {
            sh.checks.iter_mut().for_each(|c| c.2 = on);
        }
        let m = ui.global::<AppState>().get_sheet_checks();
        for i in 0..m.row_count() {
            if let Some(mut c) = m.row_data(i) {
                c.checked = on;
                m.set_row_data(i, c);
            }
        }
    });
    cb!(on_choice_changed, |ui, st, i: i32| {
        if let Some(sh) = st.borrow_mut().sheet.as_mut() {
            sh.choice = i.max(0) as usize;
        }
        update_preflight(&ui, st);
    });
    {
        let runner = runner.clone();
        cb!(on_run_op, |ui, st| { run_sheet(&ui, st, &runner); });
    }
    {
        let runner = runner.clone();
        cb!(on_retry, |ui, st| {
            let last = st.borrow().last.clone();
            if let Some((id, c)) = last {
                run_ctx(&ui, st, &runner, id, c);
            }
        });
    }
    {
        let cancel = runner.cancel.clone();
        cb!(on_cancel_op, |ui, _st| {
            cancel.store(true, Relaxed);
            ui.global::<AppState>().set_status_lead("Stopping…".into());
        });
    }
    cb!(on_add_files, |ui, st| {
        if st.borrow().prj.is_none() {
            ui.global::<AppState>().set_notice("Create or open a project first.".into());
            return;
        }
        if cfg!(target_os = "android") {
            // shortcut: NativeActivity cannot receive a picker result without Java glue; copy with a file manager for now.
            let p = st.borrow().prj.as_ref().map(|p| p.input().display().to_string()).unwrap_or_default();
            ui.global::<AppState>().set_notice(format!("Copy firmware files into {p} with a file manager, then refresh.").into());
            return;
        }
        let w = ui.as_weak();
        std::thread::spawn(move || {
            let picked = pick_files();
            if !picked.is_empty() {
                post(&w, move |ui| ui.global::<AppState>().invoke_files_picked(picked.into()));
            }
        });
    });
    {
        let runner = runner.clone();
        cb!(on_files_picked, |ui, st, list: SharedString| {
            let Some(prj) = st.borrow().prj.clone() else { return };
            let checks: Vec<(String, PathBuf, bool)> =
                list.lines().filter(|l| !l.trim().is_empty()).map(|l| (String::new(), PathBuf::from(l.trim()), true)).collect();
            let c = ops::Ctx { prj, input: None, fields: vec![], choice: 0, checks };
            run_ctx(&ui, st, &runner, "add_files", c);
        });
    }
    cb!(on_set_workspace, |ui, st, path: SharedString| {
        let p = PathBuf::from(path.trim());
        if path.trim().is_empty() {
            return;
        }
        if open_workspace(&ui, st, p.clone()) {
            let _ = std::fs::write(desktop_conf(), p.display().to_string());
            ui.global::<AppState>().set_screen(0);
        }
    });
    #[cfg(target_os = "android")]
    {
        cb!(on_grant_storage, |ui, st| {
            let s = ui.global::<AppState>();
            let app = st.borrow().app.clone();
            match app.as_ref().map(open_all_files_settings) {
                Some(Err(_)) => s.set_storage_msg("Open Settings › Apps › RomTools › All files access and turn it on.".into()),
                _ => s.set_storage_msg("Access is still off. Turn on \"Allow access to manage all files\" for RomTools.".into()),
            }
            s.set_storage_retry(true);
        });
        cb!(on_use_app_storage, |ui, st| {
            let app = st.borrow().app.clone();
            if let Some(m) = app.as_ref().and_then(app_storage_marker) {
                let _ = std::fs::write(m, b"1");
            }
            android_storage(&ui, st);
        });
        android_storage(ui, &st);
        // Notice the grant when the user comes back from Settings.
        let timer = slint::Timer::default();
        let (w, st2) = (ui.as_weak(), st.clone());
        timer.start(slint::TimerMode::Repeated, Duration::from_secs(1), move || {
            if let Some(ui) = w.upgrade() {
                let s = ui.global::<AppState>();
                if s.get_screen() == 1 || s.get_app_storage() {
                    android_storage(&ui, &st2);
                }
            }
        });
        std::mem::forget(timer); // lives for the app's lifetime
    }
    #[cfg(not(target_os = "android"))]
    {
        let saved = std::fs::read_to_string(desktop_conf()).ok().map(|t| PathBuf::from(t.trim())).filter(|p| !p.as_os_str().is_empty());
        match saved {
            Some(root) => {
                open_workspace(ui, &st, root);
            }
            None => {
                s.set_workspace_path(default_root().display().to_string().into());
                s.set_screen(2);
            }
        }
    }
}

/// Shared entry for desktop (main.rs) and Android (android_main).
pub fn run() -> Result<(), slint::PlatformError> {
    run_with(St::default())
}

fn run_with(st: St) -> Result<(), slint::PlatformError> {
    let ui = AppWindow::new()?;
    build(&ui, Rc::new(RefCell::new(st)));
    ui.run()
}

/// Skia's prebuilt binary was built against a newer libc++ than any installed NDK (<= r29) ships, and needs
/// `std::__ndk1::__hash_memory(const void*, size_t)`. Every caller goes through this one out-of-line symbol,
/// so any deterministic hash is correct; FNV-1a here.
/// shortcut: drop this once the bundled NDK's libc++_shared.so exports __hash_memory (NDK r30+ presumably).
#[cfg(target_os = "android")]
#[unsafe(export_name = "_ZNSt6__ndk113__hash_memoryEPKvm")]
pub unsafe extern "C" fn ndk_hash_memory(ptr: *const u8, len: usize) -> usize {
    if len == 0 {
        return 0xcbf2_9ce4_8422_2325;
    }
    let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3)) as usize
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: slint::android::AndroidApp) {
    slint::android::init(app.clone()).expect("slint android init");
    run_with(St { app: Some(app), ..Default::default() }).expect("slint run");
}
