mod detect;
mod ops;

use detect::{size_str, sniff, Kind};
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
const BLOCKS: usize = 64;

fn platform() -> &'static str {
    if cfg!(target_os = "android") {
        "Android"
    } else if cfg!(windows) {
        "Windows"
    } else {
        "Linux"
    }
}

struct Entry {
    path: PathBuf,
    kind: Kind,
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
    rows: Vec<Option<Entry>>, // parallel to AppState.files; None = section header
    selected: Option<usize>,
    sheet: Option<Sheet>,
    #[cfg(target_os = "android")]
    app: Option<slint::android::AndroidApp>,
}

type Shared = Rc<RefCell<St>>;

fn vec_model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

fn op_row(o: &ops::OpDef) -> OpRow {
    let reason = ops::reason(o);
    OpRow {
        id: o.id.into(),
        group: o.group.to_string().into(),
        title: o.title.into(),
        desc: o.desc.into(),
        enabled: reason.is_empty(),
        reason: reason.into(),
    }
}

// ---------- workspace / projects ----------

fn desktop_conf() -> PathBuf {
    exe_dir().join("romtools-gui.conf")
}
fn exe_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_else(|| ".".into())
}

fn open_workspace(ui: &AppWindow, st: &Shared, root: PathBuf) {
    let s = ui.global::<AppState>();
    match Workspace::open(&root) {
        Ok(ws) => {
            s.set_workspace_path(root.display().to_string().replace('\\', "/").into());
            let last = ws.last().ok().flatten();
            let mut b = st.borrow_mut();
            b.prj = last;
            b.ws = Some(ws);
            drop(b);
            s.set_notice(SharedString::new());
        }
        Err(e) => s.set_notice(format!("Workspace not usable: {} ({e})", root.display()).into()),
    }
    refresh(ui, st);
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
    if let Some(prj) = b.prj.clone() {
        let files_of = |dir: PathBuf| {
            let mut v: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
            v.sort();
            v
        };
        let input = files_of(prj.input());
        let mut dirs: Vec<(PathBuf, Kind)> =
            prj.extracted_partitions().unwrap_or_default().into_iter().map(|n| (prj.dir.join(n), Kind::PartDir)).collect();
        let boot = prj.dir.join("boot");
        let mut boots: Vec<PathBuf> = std::fs::read_dir(&boot).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.join(romtools_core::bootimg::INFO_FILE).is_file()).collect();
        boots.sort();
        dirs.extend(boots.into_iter().map(|p| (p, Kind::BootDir)));
        let output = files_of(prj.output());

        let section = |title: &str, list: Vec<(PathBuf, Kind)>, items: &mut Vec<FileItem>, rows: &mut Vec<Option<Entry>>| {
            items.push(FileItem { header: true, name: format!("{title} · {}", list.len()).into(), ..Default::default() });
            rows.push(None);
            for (path, kind) in list {
                let is_dir = path.is_dir();
                let size = if is_dir { "folder".into() } else { size_str(std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0)) };
                let mut name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                if is_dir {
                    name.push('/');
                }
                items.push(FileItem {
                    header: false,
                    name: name.into(),
                    path: path.display().to_string().into(),
                    kind: kind.badge().into(),
                    size: size.into(),
                });
                rows.push(Some(Entry { path, kind }));
            }
        };
        section("Input", input.into_iter().map(|p| { let k = sniff(&p); (p, k) }).collect(), &mut items, &mut rows);
        section("Partition folders", dirs, &mut items, &mut rows);
        section("Output", output.into_iter().map(|p| { let k = sniff(&p); (p, k) }).collect(), &mut items, &mut rows);
    }
    // keep the selection if the same path is still listed
    let prev = b.selected.and_then(|i| b.rows.get(i)).and_then(|r| r.as_ref()).map(|e| e.path.clone());
    b.rows = rows;
    b.selected = prev.and_then(|p| b.rows.iter().position(|r| r.as_ref().is_some_and(|e| e.path == p)));
    let sel = b.selected;
    drop(b);
    s.set_files(vec_model(items));
    s.set_selected(sel.map_or(-1, |i| i as i32));
    select(ui, st, sel);
}

fn select(ui: &AppWindow, st: &Shared, i: Option<usize>) {
    let s = ui.global::<AppState>();
    let mut b = st.borrow_mut();
    b.selected = i.filter(|&i| b.rows.get(i).is_some_and(Option::is_some));
    match b.selected.and_then(|i| b.rows[i].as_ref()) {
        Some(e) => {
            let name = e.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            s.set_selected_name(name.clone().into());
            s.set_selected_kind(e.kind.badge().into());
            s.set_facts(detect::facts(&e.path, e.kind).into());
            let rows: Vec<OpRow> = ops::for_kind(e.kind, &name).into_iter().filter_map(ops::find).map(op_row).collect();
            s.set_file_ops(vec_model(rows));
        }
        None => {
            s.set_selected(-1);
            s.set_file_ops(vec_model(vec![]));
        }
    }
}

// ---------- operation sheet ----------

fn open_sheet(ui: &AppWindow, st: &Shared, id: &str) {
    let s = ui.global::<AppState>();
    let Some(def) = ops::find(id) else { return };
    let mut b = st.borrow_mut();
    let Some(prj) = b.prj.clone() else {
        s.set_notice("Create or open a project first".into());
        return;
    };
    // candidate inputs: every listed item this op accepts; the selected item first (file-first)
    let selected = b.selected.and_then(|i| b.rows[i].as_ref()).map(|e| e.path.clone());
    let mut inputs: Vec<PathBuf> = Vec::new();
    let mut has_input = true;
    for e in b.rows.iter().flatten() {
        let name = e.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        match ops::accepts(id, e.kind, &name) {
            None => has_input = false,
            Some(true) => inputs.push(e.path.clone()),
            Some(false) => {}
        }
    }
    if ops::accepts(id, Kind::Unknown, "").is_none() {
        has_input = false;
        inputs.clear();
    }
    let input = selected.and_then(|p| inputs.iter().position(|x| *x == p)).unwrap_or(0);
    b.sheet = Some(Sheet { op: def.id, inputs, input, fields: vec![], choice: 0, checks: vec![], note: String::new() });
    drop(b);
    s.set_sheet_title(def.title.into());
    s.set_sheet_desc(def.desc.into());
    s.set_sheet_has_input(has_input);
    let shown: Vec<SharedString> = st.borrow().sheet.as_ref().unwrap().inputs.iter().map(|p| short_path(&prj, p).into()).collect();
    s.set_sheet_inputs(vec_model(shown));
    s.set_sheet_input_index(input as i32);
    s.set_sheet_choice(0);
    load_sheet_options(ui, st);
    s.set_sheet_open(true);
}

fn short_path(prj: &Project, p: &Path) -> String {
    p.strip_prefix(&prj.dir).unwrap_or(p).display().to_string().replace('\\', "/")
}

/// Fields / checklist depend on the chosen input (payload partitions, chunk names): rebuild them.
fn load_sheet_options(ui: &AppWindow, st: &Shared) {
    let s = ui.global::<AppState>();
    let mut b = st.borrow_mut();
    let Some(prj) = b.prj.clone() else { return };
    let Some(sh) = b.sheet.as_mut() else { return };
    let input = sh.inputs.get(sh.input).cloned();
    let spec = ops::sheet(sh.op, &prj, input.as_deref());
    sh.fields = spec.fields.iter().map(|f| f.1.clone()).collect();
    sh.checks = spec.checks.iter().map(|c| (c.0.clone(), c.2.clone(), c.3)).collect();
    sh.note = spec.note.clone();
    s.set_sheet_fields(vec_model(
        spec.fields.iter().map(|f| Field { label: f.0.into(), value: f.1.clone().into(), hint: f.2.into() }).collect(),
    ));
    s.set_sheet_choice_label(spec.choice_label.into());
    s.set_sheet_choices(vec_model(spec.choices.iter().map(|c| SharedString::from(*c)).collect()));
    s.set_sheet_checks_label(spec.checks_label.into());
    s.set_sheet_checks(vec_model(
        spec.checks.iter().map(|c| CheckItem { name: c.0.clone().into(), size: size_str(c.1).into(), checked: c.3 }).collect(),
    ));
    drop(b);
    update_preflight(ui, st);
}

fn ctx(b: &St) -> Option<(&'static str, ops::Ctx)> {
    let sh = b.sheet.as_ref()?;
    Some((
        sh.op,
        ops::Ctx {
            prj: b.prj.clone()?,
            input: sh.inputs.get(sh.input).cloned(),
            fields: sh.fields.clone(),
            choice: sh.choice,
            checks: sh.checks.clone(),
        },
    ))
}

fn update_preflight(ui: &AppWindow, st: &Shared) {
    let s = ui.global::<AppState>();
    let b = st.borrow();
    let Some((id, c)) = ctx(&b) else { return };
    let has_input = s.get_sheet_has_input();
    let dest = ops::dest(id, &c.prj, c.input.as_deref(), &c.fields);
    s.set_sheet_dest(dest.display().to_string().replace('\\', "/").into());
    let note = b.sheet.as_ref().map(|x| x.note.clone()).unwrap_or_default();
    let (msg, ok) = if !note.is_empty() {
        (note, false)
    } else if has_input && c.input.is_none() {
        ("Choose an input".to_string(), false)
    } else if dest.is_file() {
        (format!("{} exists and will be overwritten", dest.file_name().unwrap_or_default().to_string_lossy()), true)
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

fn hms(d: Duration) -> String {
    let s = d.as_secs();
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

fn push_log(ui: &AppWindow, lines: Vec<LogLine>) {
    let m = ui.global::<AppState>().get_log();
    if let Some(v) = m.as_any().downcast_ref::<VecModel<LogLine>>() {
        for l in lines {
            v.push(l);
        }
        let extra = v.row_count().saturating_sub(LOG_CAP);
        if extra > 0 {
            (0..extra).for_each(|_| { v.remove(0); });
        }
    }
}

/// state: 0 pending, 1 done, 2 current, 3 failed, 4 success
fn paint_segs(ui: &AppWindow, frac: f32, finish: Option<bool>) {
    let m = ui.global::<AppState>().get_segs();
    let Some(v) = m.as_any().downcast_ref::<VecModel<Seg>>() else { return };
    let total: f32 = (0..v.row_count()).filter_map(|i| v.row_data(i)).map(|s| s.weight).sum::<f32>().max(f32::MIN_POSITIVE);
    let mut start = 0.0;
    for i in 0..v.row_count() {
        let Some(mut s) = v.row_data(i) else { continue };
        let (a, b) = (start / total, (start + s.weight) / total);
        start += s.weight;
        let (state, fill) = match finish {
            Some(true) => (4, 1.0),
            Some(false) if frac >= a && frac < b => (3, 1.0),
            _ if frac >= b => (1, 1.0),
            _ if frac > a => (2, (frac - a) / (b - a)),
            Some(false) => (s.state, s.fill),
            None => (0, 0.0),
        };
        if s.state != state || (s.fill - fill).abs() > 0.004 {
            s.state = state;
            s.fill = fill;
            v.set_row_data(i, s);
        }
    }
}

struct UiProgress {
    weak: Weak<AppWindow>,
    cancel: Arc<AtomicBool>,
    start: Instant,
    last: Option<Instant>,
    bytes: bool,
    frac: Arc<Mutex<f32>>,
}

impl Progress for UiProgress {
    fn step(&mut self, label: &str, done: u64, total: u64) -> bool {
        let now = Instant::now();
        if self.last.is_none_or(|l| now - l >= Duration::from_millis(50)) || done >= total {
            self.last = Some(now);
            let el = (now - self.start).as_secs_f64().max(0.001);
            let frac = if total > 0 { (done as f64 / total as f64).min(1.0) as f32 } else { 0.0 };
            *self.frac.lock().unwrap() = frac;
            let line = if !self.bytes {
                format!("{label} · {done} / {total} items · {} elapsed", hms(Duration::from_secs_f64(el)))
            } else if total > 0 {
                let rate = done as f64 / el;
                let left = if rate > 0.0 { (total - done.min(total)) as f64 / rate } else { 0.0 };
                format!(
                    "{label} · {} / {} · {}/s · {} left",
                    size_str(done),
                    size_str(total),
                    size_str(rate as u64),
                    hms(Duration::from_secs_f64(left))
                )
            } else {
                format!("{label} · {} · {} elapsed", size_str(done), hms(Duration::from_secs_f64(el)))
            };
            post(&self.weak, move |ui| {
                ui.global::<AppState>().set_op_line(line.into());
                paint_segs(ui, frac, None);
            });
        }
        !self.cancel.load(Relaxed)
    }
}

fn run_op(ui: &AppWindow, st: &Shared, runner: &Runner) {
    let s = ui.global::<AppState>();
    if s.get_running() {
        return;
    }
    let b = st.borrow();
    let Some((id, c)) = ctx(&b) else { return };
    let prj = c.prj.clone();
    drop(b);
    let title = ops::find(id).map_or(id, |o| o.title).to_string();
    let plan = match ops::plan(id, c) {
        Ok(p) => p,
        Err(e) => {
            s.set_sheet_preflight(e.into());
            s.set_sheet_can_run(false);
            return;
        }
    };
    s.set_sheet_open(false);
    s.set_running(true);
    s.set_op_status("Running".into());
    s.set_op_title(title.clone().into());
    s.set_op_line("starting".into());
    s.set_op_result(SharedString::new());
    let segs: Vec<Seg> = if plan.weights.is_empty() {
        (0..BLOCKS).map(|_| Seg { label: SharedString::new(), weight: 1.0, state: 0, fill: 0.0 }).collect()
    } else {
        plan.weights.iter().map(|(n, w)| Seg { label: n.into(), weight: w.max(1.0), state: 0, fill: 0.0 }).collect()
    };
    s.set_segs(vec_model(segs));
    runner.cancel.store(false, Relaxed);

    let weak = ui.as_weak();
    let cancel = runner.cancel.clone();
    let start = Instant::now();
    let dest = plan.dest.clone();
    std::thread::spawn(move || {
        let lines: Arc<Mutex<Vec<String>>> = Arc::default();
        let log = {
            let (weak, lines) = (weak.clone(), lines.clone());
            move |level: &str, msg: String| {
                let t = hms(start.elapsed());
                lines.lock().unwrap().push(format!("{t} {level:<5} {msg}"));
                let l = LogLine { time: t.into(), level: level.into(), msg: msg.into() };
                post(&weak, move |ui| push_log(ui, vec![l]));
            }
        };
        log("INFO", format!("{title} → {}", dest.display()));
        let frac = Arc::new(Mutex::new(0.0f32));
        let mut prog = UiProgress { weak: weak.clone(), cancel: cancel.clone(), start, last: None, bytes: plan.bytes, frac: frac.clone() };
        let r = (plan.job)(&mut prog, &log);
        let took = hms(start.elapsed());
        let (status, result, ok) = match r {
            Ok(msg) => {
                log("INFO", format!("done in {took}: {msg}"));
                ("Done", format!("{msg} · {took}"), Some(true))
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {
                log("WARN", "cancelled by user; finished files kept; single-file outputs removed, multi-file ops may leave a partial file".into());
                ("Cancelled", format!("Stopped after {took}. Finished files were kept. Single-file outputs were removed; multi-image operations may leave one partial image in the destination."), None)
            }
            Err(e) => {
                log("ERROR", e.to_string());
                ("Failed", format!("{e} · see log"), Some(false))
            }
        };
        // persist the log per project: <project>/logs/<unix time>_<op>.log
        let logs = prj.dir.join("logs");
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        if std::fs::create_dir_all(&logs).is_ok() {
            let _ = std::fs::write(logs.join(format!("{secs}_{id}.log")), lines.lock().unwrap().join("\n") + "\n");
        }
        let f = *frac.lock().unwrap();
        post(&weak, move |ui| {
            let s = ui.global::<AppState>();
            s.set_running(false);
            s.set_op_status(status.into());
            s.set_op_result(result.into());
            if ok.is_some() {
                paint_segs(ui, f, ok);
            }
            s.invoke_refresh();
        });
    });
}

fn open_path(ui: &AppWindow, p: &Path) {
    if cfg!(target_os = "android") {
        ui.global::<AppState>().set_notice(format!("Path: {}", p.display()).into());
        return;
    }
    let _ = std::fs::create_dir_all(p);
    let prog = if cfg!(windows) { "explorer" } else { "xdg-open" };
    if let Err(e) = std::process::Command::new(prog).arg(p).spawn() {
        ui.global::<AppState>().set_notice(format!("Cannot open {}: {e}", p.display()).into());
    }
}

// ---------- Android storage ----------

/// All-files access granted <=> we can write in shared storage.
#[cfg(target_os = "android")]
fn can_write(dir: &Path) -> bool {
    let probe = dir.join(".romtools_probe");
    std::fs::create_dir_all(dir).is_ok() && std::fs::write(&probe, b"").is_ok() && std::fs::remove_file(&probe).is_ok()
}

#[cfg(target_os = "android")]
const SHARED_ROOT: &str = "/storage/emulated/0/RomTools";

#[cfg(target_os = "android")]
fn app_storage_marker(app: &slint::android::AndroidApp) -> Option<PathBuf> {
    app.internal_data_path().map(|p| p.join("use_app_storage"))
}

#[cfg(target_os = "android")]
fn app_storage_root(app: &slint::android::AndroidApp) -> Option<PathBuf> {
    app.external_data_path().map(|p| p.join("RomTools"))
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
        let pkg = env.get_string(&pkg.into())?.to_str().unwrap_or("dev.romtools.app").to_string();
        let uri_s = env.new_string(format!("package:{pkg}"))?;
        let uri = env
            .call_static_method("android/net/Uri", "parse", "(Ljava/lang/String;)Landroid/net/Uri;", &[JValue::Object(&uri_s)])?
            .l()?;
        let intent = env.new_object(
            "android/content/Intent",
            "(Ljava/lang/String;Landroid/net/Uri;)V",
            &[JValue::Object(&action), JValue::Object(&uri)],
        )?;
        env.call_method(&activity, "startActivity", "(Landroid/content/Intent;)V", &[JValue::Object(&intent)])?;
        Ok(())
    })();
    if r.is_err() {
        let _ = env.exception_clear();
    }
    r.map_err(|e| e.to_string())
}

#[cfg(target_os = "android")]
fn android_storage(ui: &AppWindow, st: &Shared) {
    let s = ui.global::<AppState>();
    let app = st.borrow().app.clone();
    let Some(app) = app else { return };
    let shared = PathBuf::from(SHARED_ROOT);
    if can_write(&shared) {
        s.set_storage_state(0);
        open_workspace(ui, st, shared);
    } else if app_storage_marker(&app).is_some_and(|m| m.exists()) {
        s.set_storage_state(0);
        if let Some(root) = app_storage_root(&app) {
            open_workspace(ui, st, root);
        }
        s.set_notice("App storage: other apps cannot open these files. Grant All-files access in system settings to switch.".into());
    } else {
        s.set_storage_state(1);
    }
}

// ---------- entry ----------

fn build(ui: &AppWindow, st: Shared) {
    let s = ui.global::<AppState>();
    s.set_platform(platform().into());
    let t = ui.global::<Theme>();
    t.set_touch(cfg!(target_os = "android"));
    // shortcut: Plex Sans / JetBrains Mono are not bundled yet; use the platform's UI + mono faces until they are.
    let (sans, mono) = match platform() {
        "Windows" => ("Segoe UI", "Consolas"),
        "Android" => ("Roboto", "monospace"),
        _ => ("IBM Plex Sans", "monospace"),
    };
    t.set_font_sans(sans.into());
    t.set_font_mono(mono.into());
    s.set_all_ops(vec_model(ops::OPS.iter().map(op_row).collect()));
    s.set_log(vec_model(Vec::<LogLine>::new()));
    s.set_segs(vec_model((0..BLOCKS).map(|_| Seg { label: SharedString::new(), weight: 1.0, state: 0, fill: 0.0 }).collect()));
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

    cb!(on_navigate, |ui, _st, page: i32| {
        let s = ui.global::<AppState>();
        s.set_page(page);
        let rows: Vec<OpRow> = ops::OPS.iter().filter(|o| o.group == page).map(op_row).collect();
        s.set_page_ops(vec_model(rows));
    });
    cb!(on_refresh, |ui, st| { refresh(&ui, st); });
    cb!(on_select_file, |ui, st, i: i32| { select(&ui, st, usize::try_from(i).ok()); });
    cb!(on_pick_project, |ui, st, i: i32| {
        let r = {
            let b = st.borrow();
            let ws = b.ws.clone();
            ws.and_then(|ws| ws.list().ok().and_then(|n| n.get(i as usize).cloned()).map(|n| ws.open_project(&n)))
        };
        match r {
            Some(Ok(p)) => {
                let mut b = st.borrow_mut();
                b.prj = Some(p);
                b.selected = None;
            }
            Some(Err(e)) => ui.global::<AppState>().set_notice(e.to_string().into()),
            None => {}
        }
        refresh(&ui, st);
    });
    cb!(on_create_project, |ui, st, name: SharedString| {
        let s = ui.global::<AppState>();
        let r = st.borrow().ws.as_ref().map(|ws| ws.create(name.trim()));
        match r {
            Some(Ok(p)) => {
                let mut b = st.borrow_mut();
                b.prj = Some(p);
                b.selected = None;
                drop(b);
                s.set_dialog_error(SharedString::new());
                s.set_new_project_open(false);
                refresh(&ui, st);
            }
            Some(Err(e)) => s.set_dialog_error(e.to_string().into()),
            None => s.set_dialog_error("No workspace folder: set one in Settings".into()),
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
                refresh(&ui, st);
            }
            Some(Err(e)) => s.set_dialog_error(format!("{e} (a file may be open in another program)").into()),
            None => {}
        }
    });
    cb!(on_open_folder, |ui, st, which: SharedString| {
        let b = st.borrow();
        let p = match (which.as_str(), &b.prj) {
            ("input", Some(p)) => Some(p.input()),
            ("logs", Some(p)) => Some(p.dir.join("logs")),
            ("selected", _) => b.selected.and_then(|i| b.rows[i].as_ref()).map(|e| {
                if e.path.is_dir() { e.path.clone() } else { e.path.parent().unwrap_or(&e.path).to_path_buf() }
            }),
            _ => None,
        };
        drop(b);
        if let Some(p) = p {
            open_path(&ui, &p);
        }
    });
    cb!(on_copy_log, |ui, st| {
        let p = st.borrow().prj.as_ref().map(|p| p.dir.join("logs"));
        if let Some(p) = p {
            open_path(&ui, &p);
        }
    });
    cb!(on_open_op, |ui, st, id: SharedString| { open_sheet(&ui, st, &id); });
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
        cb!(on_run_op, |ui, st| { run_op(&ui, st, &runner); });
    }
    {
        let cancel = runner.cancel.clone();
        cb!(on_cancel_op, |ui, _st| {
            cancel.store(true, Relaxed);
            ui.global::<AppState>().set_op_line("stopping…".into());
        });
    }
    cb!(on_set_workspace, |ui, st, path: SharedString| {
        let p = PathBuf::from(path.trim());
        if path.trim().is_empty() {
            return;
        }
        let _ = std::fs::write(desktop_conf(), p.display().to_string());
        st.borrow_mut().selected = None;
        open_workspace(&ui, st, p);
    });
    #[cfg(target_os = "android")]
    {
        cb!(on_grant_storage, |ui, st| {
            let app = st.borrow().app.clone();
            if let Some(Err(e)) = app.as_ref().map(open_all_files_settings) {
                ui.global::<AppState>().set_notice(format!("Open Settings › Apps › RomTools › All files access ({e})").into());
            }
        });
        cb!(on_recheck_storage, |ui, st| { android_storage(&ui, st); });
        cb!(on_use_app_storage, |ui, st| {
            let app = st.borrow().app.clone();
            if let Some(m) = app.as_ref().and_then(app_storage_marker) {
                let _ = std::fs::write(m, b"1");
            }
            android_storage(&ui, st);
        });
        android_storage(ui, &st);
    }
    #[cfg(not(target_os = "android"))]
    {
        let root = std::fs::read_to_string(desktop_conf())
            .ok()
            .map(|t| PathBuf::from(t.trim()))
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| exe_dir().join("workspace"));
        open_workspace(ui, &st, root);
    }
    s.invoke_navigate(0);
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
