//! Roda de conversão: um anel de vidro em volta do arquivo, com os formatos possíveis.
//! Abre pelo Ctrl+Alt+C (seleção do Explorer), pelo botão direito do Explorer ou ao soltar
//! arquivos na ilha. A conversão roda numa thread curta; fechada, a roda não gasta nada.
//! Teclado: setas escolhem, Enter converte, 1–9 atalho direto, Esc fecha.

use std::cell::RefCell;
use std::f32::consts::{PI, TAU};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D_SIZE_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
    ID2D1Factory, ID2D1PathGeometry,
};
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::w;
use windows_numerics::Vector2 as D2D_POINT_2F;

use vitral_convert::{Action, Caps, Kind};
use vitral_glass::capture::Capture;
use vitral_glass::{Quality, ShapeRect};
use vitral_render::Gpu;

use crate::draw::{Ctx, rect};
use crate::glasswin::{GlassWin, panel_params};
use crate::text;

/// Avisos para a janela principal. `wparam`: CLOSED, SHELF (`Box<Vec<PathBuf>>`), DONE (`Box<Outcome>`),
/// BACKGROUND (`Box<Background>`) ou PROGRESS (`(job, permille)` empacotado no `lparam`).
pub const WM_APP_CONV: u32 = WM_APP + 48;
pub const CLOSED: usize = 0;
pub const SHELF: usize = 1;
pub const DONE: usize = 2;
pub const BACKGROUND: usize = 3;
pub const PROGRESS: usize = 4;
const WM_MOUSE_LEAVE: u32 = 0x02A3;
const TIMER: usize = 1;
const PERMILLE_BITS: u32 = 11;
// O mesmo atômico guarda a porcentagem e a ativação dos avisos na ilha.
const IN_BACKGROUND: u32 = 1 << 31;
const PERMILLE_MASK: u64 = (1 << PERMILLE_BITS) - 1;

/// Diâmetro da roda e raios (pixels lógicos).
const D: f32 = 344.0;
const R_OUT: f32 = 164.0;
const R_IN: f32 = 80.0;
const R_CENTER: f32 = 70.0;

/// Fim de uma conversão (vem da thread de trabalho).
pub struct Outcome {
    pub job: u64,
    pub result: Result<Vec<PathBuf>, &'static str>,
    pub cancelled: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Item {
    Conv(Action),
    /// Guardar na prateleira (só quando os arquivos foram soltos na ilha).
    Shelf,
}

#[derive(Clone, Copy, PartialEq)]
enum Hit {
    Seg(usize),
    Center,
}

enum State {
    Choose,
    Run {
        job: u64,
        action: Action,
        progress: Arc<AtomicU32>,
        done: Arc<AtomicBool>,
        cancel: Option<Arc<AtomicBool>>,
        started: Instant,
        last: u32,
    },
    Done { files: Vec<PathBuf>, at: Instant, cancelled: bool },
    Fail { message: &'static str },
}

struct Fmts {
    label: IDWriteTextFormat,
    icon: IDWriteTextFormat,
    icon_big: IDWriteTextFormat,
    badge: IDWriteTextFormat,
    small: IDWriteTextFormat,
    wrap: IDWriteTextFormat,
}

struct Wheel {
    win: GlassWin,
    owner: HWND,
    fmts: Fmts,
    files: Vec<PathBuf>,
    shelf: bool,
    caps: Caps,
    items: Vec<Item>,
    /// Já está na segunda volta ("Reduzir" → tamanhos).
    sizes: bool,
    state: State,
    hover: Option<Hit>,
    press: Option<Hit>,
    /// Escolhido pelo teclado.
    sel: Option<usize>,
    mouse: Option<(f32, f32)>,
    tracking: bool,
    opened: Instant,
    /// Até quando novos arquivos do menu do Explorer entram nesta mesma roda.
    batch_until: Option<Instant>,
    outside_since: Option<Instant>,
    /// Demonstração: não fecha sozinha.
    pinned: bool,
    dirty: bool,
}

thread_local! {
    static OPEN: RefCell<Option<Wheel>> = const { RefCell::new(None) };
}
static NEXT_JOB: AtomicU64 = AtomicU64::new(1);

/// Empacota `(job, permille)` no `LPARAM` sem alocar na heap (0 = desconhecido, 1..=1000 = fração).
pub fn pack_progress(job: u64, permille: u16) -> isize {
    let p = permille.min(1000) as u64;
    ((job << PERMILLE_BITS) | (p & PERMILLE_MASK)) as isize
}

pub fn unpack_progress(lp: isize) -> (u64, u16) {
    let v = lp as u64;
    (v >> PERMILLE_BITS, ((v & PERMILLE_MASK) as u16).min(1000))
}

pub struct Background {
    info: crate::island::ConvProgress,
    done: Arc<AtomicBool>,
}

impl Background {
    pub fn active(self) -> Option<crate::island::ConvProgress> {
        (!self.done.load(Ordering::Acquire)).then_some(self.info)
    }
}

fn progress_value(word: u32) -> u32 {
    word & !IN_BACKGROUND
}

/// Retorna true se os avisos já foram ativados. O fechamento da roda
/// recupera o progresso anterior ao ponto de ativação no mesmo atômico.
fn record_progress(progress: &AtomicU32, permille: u32) -> bool {
    if progress.fetch_max(permille, Ordering::Relaxed) & IN_BACKGROUND == 0 {
        return false;
    }
    progress.fetch_max(IN_BACKGROUND | permille, Ordering::Relaxed);
    true
}

fn post_progress(owner: HWND, job: u64, permille: u32) {
    unsafe {
        let _ = PostMessageW(Some(owner), WM_APP_CONV, WPARAM(PROGRESS), LPARAM(pack_progress(job, permille as u16)));
    }
}

fn progress_step(permille: u32) -> u32 {
    if permille == 0 || permille >= 1000 { 0 } else { (permille / 10).max(1) }
}

fn action_is_verb(a: Action) -> bool {
    matches!(a, Action::Extract | Action::Ocr | Action::Shrink)
}

fn fonts(dw: &IDWriteFactory, s: f32) -> windows_core::Result<Fmts> {
    let ui = w!("Segoe UI");
    let icons = w!("Segoe MDL2 Assets");
    let c = DWRITE_TEXT_ALIGNMENT_CENTER;
    let wrap = text::format(dw, ui, DWRITE_FONT_WEIGHT_NORMAL, 12.0 * s, c)?;
    unsafe {
        wrap.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
    }
    Ok(Fmts {
        label: text::format(dw, ui, DWRITE_FONT_WEIGHT_SEMI_BOLD, 12.5 * s, c)?,
        icon: text::format(dw, icons, DWRITE_FONT_WEIGHT_NORMAL, 17.0 * s, c)?,
        icon_big: text::format(dw, icons, DWRITE_FONT_WEIGHT_NORMAL, 30.0 * s, c)?,
        badge: text::format(dw, ui, DWRITE_FONT_WEIGHT_SEMI_BOLD, 17.0 * s, c)?,
        small: text::format(dw, ui, DWRITE_FONT_WEIGHT_NORMAL, 11.5 * s, c)?,
        wrap,
    })
}

fn items_for(files: &[PathBuf], caps: &Caps, shelf: bool) -> Vec<Item> {
    let mut v: Vec<Item> = vitral_convert::targets(files, caps).into_iter().map(Item::Conv).collect();
    if shelf {
        v.truncate(9);
        v.insert(0, Item::Shelf);
    }
    v
}

/// Abre a roda em volta de `at` (ponto da tela). `batch`: veio do menu do Explorer
/// (cada arquivo selecionado chega em separado; os que chegam logo depois entram na mesma roda).
pub fn open(gpu: &Gpu, owner: HWND, prints: bool, files: Vec<PathBuf>, at: POINT, shelf: bool, batch: bool) -> windows_core::Result<()> {
    if files.is_empty() {
        return Ok(());
    }
    let merged = OPEN.with(|o| {
        let Ok(mut g) = o.try_borrow_mut() else { return false };
        let Some(w) = g.as_mut() else { return false };
        if !(batch && matches!(w.state, State::Choose) && w.batch_until.is_some_and(|t| Instant::now() < t)) {
            return false;
        }
        for f in files.iter() {
            if !w.files.contains(f) {
                w.files.push(f.clone());
            }
        }
        w.items = items_for(&w.files, &w.caps, w.shelf);
        w.sizes = false;
        w.batch_until = Some(Instant::now() + Duration::from_millis(600));
        w.hover = None;
        w.sel = None;
        w.dirty = true;
        true
    });
    if merged {
        return Ok(());
    }
    close();
    let caps = Caps::detect();
    let items = items_for(&files, &caps, shelf);
    if items.is_empty() {
        return Ok(());
    }
    let hmon = unsafe { MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST) };
    let area = crate::sys::monitor_info(hmon).rcWork;
    let s = crate::sys::monitor_scale(hmon);
    let d = (D * s).round() as i32;
    let left = (at.x - d / 2).clamp(area.left, (area.right - d).max(area.left));
    let top = (at.y - d / 2).clamp(area.top, (area.bottom - d).max(area.top));
    let mut params = panel_params(D / 2.0);
    params.tint = [0.04, 0.045, 0.06, 0.62];
    params.cursor_radius = 110.0;
    params.cursor_intensity = 0.08;
    let win = GlassWin::new(gpu, RECT { left, top, right: left + d, bottom: top + d }, s, true, prints, params)?;
    let fmts = fonts(&gpu.dwrite, s)?;
    win.show_animated(true, 0.5, 0.5);
    unsafe {
        let _ = SetForegroundWindow(win.hwnd);
        let _ = SetFocus(Some(win.hwnd));
        SetTimer(Some(win.hwnd), TIMER, 66, None);
    }
    log::info!("conversor: {} arquivo(s), {} opções", files.len(), items.len());
    let w = Wheel {
        win,
        owner,
        fmts,
        files,
        shelf,
        caps,
        items,
        sizes: false,
        state: State::Choose,
        hover: None,
        press: None,
        sel: None,
        mouse: None,
        tracking: false,
        opened: Instant::now(),
        batch_until: batch.then(|| Instant::now() + Duration::from_millis(600)),
        outside_since: None,
        pinned: false,
        dirty: true,
    };
    OPEN.with(|o| *o.borrow_mut() = Some(w));
    Ok(())
}

/// Demonstração e fotos de tela: fica aberta e com a opção `i` escolhida.
pub fn demo(i: usize) {
    with(|w| {
        w.pinned = true;
        w.sel = (i < w.items.len()).then_some(i);
        w.dirty = true;
    });
}

/// Demonstração da tela final ("Pronto" ou o erro).
pub fn demo_end(ok: bool) {
    with(|w| {
        w.pinned = true;
        w.state = if ok {
            let out = w.files[0].with_extension("png");
            State::Done { files: vec![out], at: Instant::now() + Duration::from_secs(3600), cancelled: false }
        } else {
            State::Fail { message: "Não deu para abrir este PDF (protegido por senha ou danificado)." }
        };
        w.dirty = true;
    });
}

pub fn close() {
    let w = OPEN.with(|o| o.try_borrow_mut().ok().and_then(|mut g| g.take()));
    if let Some(w) = &w {
        unsafe {
            let _ = KillTimer(Some(w.win.hwnd), TIMER);
        }
        if let State::Run { job, action, progress, done, .. } = &w.state {
            if !done.load(Ordering::Acquire) {
                let initial = progress_value(progress.load(Ordering::Relaxed)).min(999);
                let info = crate::island::ConvProgress {
                    job: *job,
                    label: action.label(),
                    verb: action_is_verb(*action),
                    permille: initial as u16,
                };
                let b = Box::into_raw(Box::new(Background { info, done: done.clone() }));
                unsafe {
                    if PostMessageW(Some(w.owner), WM_APP_CONV, WPARAM(BACKGROUND), LPARAM(b as isize)).is_ok() {
                        let latest = progress_value(progress.fetch_or(IN_BACKGROUND, Ordering::Relaxed)).min(999);
                        if latest > initial {
                            post_progress(w.owner, *job, latest);
                        }
                    } else {
                        drop(Box::from_raw(b));
                    }
                }
            }
        }
    }
    if let Some(w) = w {
        crate::fadeout::push(w.win, 0.5, 0.5);
    }
}

pub fn is_open() -> bool {
    OPEN.with(|o| o.try_borrow().map(|g| g.is_some()).unwrap_or(true))
}

pub fn hwnd() -> Option<HWND> {
    OPEN.with(|o| o.try_borrow().ok().and_then(|g| g.as_ref().map(|w| w.win.hwnd)))
}

pub fn screen_rect() -> Option<RECT> {
    OPEN.with(|o| o.try_borrow().ok().and_then(|g| g.as_ref().map(|w| w.win.rect)))
}

pub fn dirty() -> bool {
    OPEN.with(|o| o.try_borrow().ok().is_some_and(|g| g.as_ref().is_some_and(|w| w.dirty)))
}

fn with(f: impl FnOnce(&mut Wheel)) {
    OPEN.with(|o| {
        if let Ok(mut g) = o.try_borrow_mut() {
            if let Some(w) = g.as_mut() {
                f(w);
            }
        }
    });
}

pub fn invalidate() {
    with(|w| w.dirty = true);
}

pub fn mark_bg_dirty() {
    with(|w| {
        w.win.bg_dirty = true;
        w.dirty = true;
    });
}

/// Uma conversão terminou. `true`: a roda aberta mostrou o resultado (senão, avise na ilha).
pub fn finished(o: &Outcome) -> bool {
    let mut shown = false;
    with(|w| {
        if let State::Run { job, .. } = &w.state {
            if *job == o.job {
                w.state = match &o.result {
                    Ok(files) => State::Done { files: files.clone(), at: Instant::now(), cancelled: o.cancelled },
                    Err(m) => State::Fail { message: m },
                };
                w.dirty = true;
                shown = true;
            }
        }
    });
    shown
}

/// Abre a pasta do resultado com ele selecionado.
pub fn reveal(path: &std::path::Path) {
    use windows::Win32::UI::Shell::{SHOpenFolderAndSelectItems, SHParseDisplayName};
    let wide = windows_core::HSTRING::from(path.as_os_str());
    unsafe {
        let mut pidl = std::ptr::null_mut();
        if SHParseDisplayName(&wide, None, &mut pidl, 0, None).is_ok() && !pidl.is_null() {
            let _ = SHOpenFolderAndSelectItems(pidl, None, 0);
            windows::Win32::System::Com::CoTaskMemFree(Some(pidl as *const _));
        }
    }
}

pub fn frame(gpu: &Gpu, capture: Option<&Capture>, quality: Quality) {
    let failed = OPEN.with(|o| {
        let Ok(mut g) = o.try_borrow_mut() else { return false };
        let Some(w) = g.as_mut() else { return false };
        if !w.dirty {
            return false;
        }
        match w.frame(gpu, capture, quality) {
            Ok(()) => false,
            Err(e) => {
                log::warn!("conversor: erro ao desenhar ({e})");
                true
            }
        }
    });
    if failed {
        close();
    }
}

/// Mensagens da janela. `None`: o Windows trata.
pub fn handle(msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let mut want_close = false;
    let mut owner = None;
    let mut shelf = None;
    let r = OPEN.with(|o| {
        let Ok(mut g) = o.try_borrow_mut() else { return None };
        let w = g.as_mut()?;
        owner = Some(w.owner);
        let (r, close, sh) = w.handle(msg, wp, lp);
        want_close = close;
        shelf = sh;
        r
    });
    if let (Some(files), Some(owner)) = (shelf, owner) {
        let b = Box::into_raw(Box::new(files));
        unsafe {
            if PostMessageW(Some(owner), WM_APP_CONV, WPARAM(SHELF), LPARAM(b as isize)).is_err() {
                drop(Box::from_raw(b));
            }
        }
    }
    if want_close {
        close();
        if let Some(owner) = owner {
            unsafe {
                let _ = PostMessageW(Some(owner), WM_APP_CONV, WPARAM(CLOSED), LPARAM(0));
            }
        }
        return Some(LRESULT(0));
    }
    r
}

fn kind_icon(k: Kind) -> &'static str {
    match k {
        Kind::Image => "\u{E8B9}",
        Kind::Pdf | Kind::Document | Kind::Text => "\u{E8A5}",
        Kind::Archive => "\u{E7B8}",
        Kind::Audio => "\u{E8D6}",
        Kind::Video => "\u{E714}",
        Kind::Folder => "\u{E8B7}",
        Kind::Other => "\u{E7C3}",
    }
}

fn item_icon(i: Item) -> &'static str {
    match i {
        Item::Shelf => "\u{E718}",
        Item::Conv(a) => match a {
            Action::Image(_) | Action::PdfPages(_) => "\u{E8B9}",
            Action::Shrink | Action::Fit(_) => "\u{E73F}",
            Action::ImagesToPdf | Action::TextToRtf | Action::ToText | Action::Office(_) => "\u{E8A5}",
            Action::Ocr => "\u{E8D2}",
            Action::Compress(_) | Action::Repack(_) => "\u{E7B8}",
            Action::Extract => "\u{E838}",
            Action::Media(m) => match m {
                vitral_convert::MediaFmt::Mp4 | vitral_convert::MediaFmt::Wmv => "\u{E714}",
                _ => "\u{E8D6}",
            },
        },
    }
}

fn item_label(i: Item) -> &'static str {
    match i {
        Item::Shelf => "Guardar",
        Item::Conv(a) => a.label(),
    }
}

fn item_hint(i: Item) -> &'static str {
    match i {
        Item::Shelf => "Guarda na prateleira da ilha",
        Item::Conv(a) => a.hint(),
    }
}

/// Texto sem tradução (nomes de arquivo).
fn raw(c: &Ctx, fmt: &IDWriteTextFormat, t: &str, r: D2D_RECT_F) {
    let wide = crate::text::utf16(t);
    unsafe {
        c.d2d.DrawText(&wide, fmt, &r, c.brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
    }
}

fn pt(cx: f32, cy: f32, r: f32, a: f32) -> D2D_POINT_2F {
    D2D_POINT_2F { x: cx + r * a.cos(), y: cy + r * a.sin() }
}

/// Fatia do anel entre os ângulos `a0` e `a1` (radianos, sentido horário).
fn sector(f: &ID2D1Factory, cx: f32, cy: f32, r0: f32, r1: f32, a0: f32, a1: f32) -> windows_core::Result<ID2D1PathGeometry> {
    unsafe {
        let g = f.CreatePathGeometry()?;
        let sink = g.Open()?;
        let size = if a1 - a0 > PI { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL };
        sink.BeginFigure(pt(cx, cy, r1, a0), D2D1_FIGURE_BEGIN_FILLED);
        sink.AddArc(&D2D1_ARC_SEGMENT { point: pt(cx, cy, r1, a1), size: D2D_SIZE_F { width: r1, height: r1 }, rotationAngle: 0.0, sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE, arcSize: size });
        sink.AddLine(pt(cx, cy, r0, a1));
        sink.AddArc(&D2D1_ARC_SEGMENT { point: pt(cx, cy, r0, a0), size: D2D_SIZE_F { width: r0, height: r0 }, rotationAngle: 0.0, sweepDirection: D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE, arcSize: size });
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
        Ok(g)
    }
}

/// Arco aberto (anel de progresso).
fn arc(f: &ID2D1Factory, cx: f32, cy: f32, r: f32, a0: f32, a1: f32) -> windows_core::Result<ID2D1PathGeometry> {
    unsafe {
        let g = f.CreatePathGeometry()?;
        let sink = g.Open()?;
        let size = if a1 - a0 > PI { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL };
        sink.BeginFigure(pt(cx, cy, r, a0), D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddArc(&D2D1_ARC_SEGMENT { point: pt(cx, cy, r, a1), size: D2D_SIZE_F { width: r, height: r }, rotationAngle: 0.0, sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE, arcSize: size });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        sink.Close()?;
        Ok(g)
    }
}

fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

impl Wheel {
    fn s(&self) -> f32 {
        self.win.scale
    }

    fn center(&self) -> (f32, f32) {
        let (w, h) = self.win.size_px();
        (w / 2.0, h / 2.0)
    }

    fn step(&self) -> f32 {
        TAU / self.items.len().max(1) as f32
    }

    /// Começo da primeira fatia (a primeira fica centrada no alto).
    fn start(&self) -> f32 {
        -PI / 2.0 - self.step() / 2.0
    }

    fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        let s = self.s();
        let (cx, cy) = self.center();
        let (dx, dy) = (x - cx, y - cy);
        let d = (dx * dx + dy * dy).sqrt();
        if d <= R_CENTER * s {
            return Some(Hit::Center);
        }
        if d < R_IN * s - 2.0 || d > R_OUT * s + 2.0 {
            return None;
        }
        let a = (dy.atan2(dx) - self.start()).rem_euclid(TAU);
        let i = ((a / self.step()) as usize).min(self.items.len().saturating_sub(1));
        Some(Hit::Seg(i))
    }

    fn choosing(&self) -> bool {
        matches!(self.state, State::Choose)
    }

    /// Começa a conversão (ou guarda na prateleira). Devolve os arquivos para a prateleira, se for o caso.
    fn pick(&mut self, i: usize) -> (bool, Option<Vec<PathBuf>>) {
        let Some(item) = self.items.get(i).copied() else { return (false, None) };
        match item {
            Item::Shelf => (true, Some(self.files.clone())),
            // "Reduzir" abre os tamanhos na mesma roda: 1920 px ou até 200 KB, 500 KB, 1 MB, 2 MB.
            Item::Conv(Action::Shrink) if !self.sizes => {
                self.sizes = true;
                self.items = vitral_convert::shrink_options().into_iter().map(Item::Conv).collect();
                self.batch_until = None;
                self.hover = None;
                self.sel = None;
                // As fatias novas entram com a mesma animação da abertura.
                self.opened = Instant::now();
                self.dirty = true;
                (false, None)
            }
            Item::Conv(action) => {
                let job = NEXT_JOB.fetch_add(1, Ordering::Relaxed);
                let progress = Arc::new(AtomicU32::new(0));
                let p2 = progress.clone();

                let done = Arc::new(AtomicBool::new(false));
                let done2 = done.clone();
                let cancel = matches!(action, Action::TextToRtf | Action::ToText | Action::Media(_)).then(|| Arc::new(AtomicBool::new(false)));
                let worker_cancel = cancel.clone();
                let last_sent_pct = AtomicU32::new(0);
                let files = self.files.clone();
                let office = self.caps.office.clone();
                let owner = self.owner.0 as isize;
                log::info!("conversor: {:?} em {} arquivo(s)", action, files.len());
                let spawned = std::thread::Builder::new().name("conversor".into()).spawn(move || {
                    let f = move |x: f32| {
                        let permille = (x.clamp(0.0, 1.0) * 1000.0) as u32;
                        if record_progress(&p2, permille) {
                            let pct = progress_step(permille);
                            if pct > 0 && last_sent_pct.fetch_max(pct, Ordering::Relaxed) < pct {
                                post_progress(HWND(owner as *mut _), job, permille);
                            }
                        }
                    };
                    let r = if let Some(cancel) = worker_cancel {
                        if matches!(action, Action::Media(_)) {
                            vitral_convert::run_media_batch(action, &files, &f, &cancel)
                                .map(|batch| (batch.files, batch.cancelled))
                        } else {
                            vitral_convert::run_text_batch(action, &files, &f, &cancel)
                                .map(|batch| (batch.files, batch.cancelled))
                        }
                    } else {
                        let result = vitral_convert::run(action, &files, &office, &f);
                        unsafe { windows::Win32::System::Com::CoUninitialize() };
                        result.map(|paths| (paths, false))
                    };
                    let (result, cancelled) = match r {
                        Ok((paths, cancelled)) => {
                            log::info!("conversor: {} ({} arquivo(s) novo(s))", if cancelled { "cancelado" } else { "pronto" }, paths.len());
                            (Ok(paths), cancelled)
                        }
                        Err(e) => {
                            log::warn!("conversor: {} ({})", e.message, e.detail);
                            (Err(e.message), false)
                        }
                    };
                    done2.store(true, Ordering::Release);
                    unsafe {
                        let b = Box::into_raw(Box::new(Outcome { job, result, cancelled }));
                        if PostMessageW(Some(HWND(owner as *mut _)), WM_APP_CONV, WPARAM(DONE), LPARAM(b as isize)).is_err() {
                            drop(Box::from_raw(b));
                        }
                    }
                });
                self.state = match spawned {
                    Ok(_) => State::Run { job, action, progress, done, cancel, started: Instant::now(), last: 0 },
                    Err(_) => State::Fail { message: "O Windows não conseguiu converter este arquivo." },
                };
                self.hover = None;
                self.dirty = true;
                (false, None)
            }
        }
    }

    /// (resposta, fechar, arquivos para a prateleira)
    fn handle(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> (Option<LRESULT>, bool, Option<Vec<PathBuf>>) {
        let ptl = || ((lp.0 & 0xffff) as i16 as f32, ((lp.0 >> 16) & 0xffff) as i16 as f32);
        match msg {
            WM_MOUSEACTIVATE => (Some(LRESULT(MA_ACTIVATE as isize)), false, None),
            WM_ACTIVATE => {
                // Clicou fora: fecha (a conversão em andamento continua e avisa na ilha).
                let inactive = (wp.0 & 0xffff) as u32 == WA_INACTIVE;
                if inactive && !self.pinned && self.opened.elapsed() > Duration::from_millis(250) && !matches!(self.state, State::Run { .. }) {
                    return (Some(LRESULT(0)), true, None);
                }
                (None, false, None)
            }
            WM_TIMER if wp.0 == TIMER => {
                let mut close = false;
                match &mut self.state {
                    State::Run { progress, last, .. } => {
                        let p = progress_value(progress.load(Ordering::Relaxed));
                        // Sem porcentagem (compactar, Office): o anel gira; com ela, só quando muda.
                        if p != *last || p == 0 {
                            *last = p;
                            self.dirty = true;
                        }
                    }
                    State::Done { at, .. } => {
                        if !self.pinned && at.elapsed() > Duration::from_secs(4) && self.hover != Some(Hit::Center) {
                            close = true;
                        }
                    }
                    State::Choose => {
                        // Sem foco (o Windows não deixou a roda passar para a frente): fecha quando o
                        // mouse fica fora dela por um tempo.
                        let fg = unsafe { GetForegroundWindow() } == self.win.hwnd;
                        let mut c = POINT::default();
                        unsafe {
                            let _ = GetCursorPos(&mut c);
                        }
                        let r = self.win.rect;
                        let inside = c.x >= r.left && c.x < r.right && c.y >= r.top && c.y < r.bottom;
                        if fg || inside || self.pinned {
                            self.outside_since = None;
                        } else if self.outside_since.get_or_insert_with(Instant::now).elapsed() > Duration::from_millis(1500) {
                            close = true;
                        }
                    }
                    State::Fail { .. } => {}
                }
                if self.opened.elapsed() < Duration::from_millis(400) {
                    self.dirty = true;
                }
                (Some(LRESULT(0)), close, None)
            }
            WM_MOUSEMOVE => {
                let (x, y) = ptl();
                if !self.tracking {
                    let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.win.hwnd, dwHoverTime: 0 };
                    unsafe {
                        let _ = TrackMouseEvent(&mut t);
                    }
                    self.tracking = true;
                }
                let h = self.hit(x, y);
                if h != self.hover {
                    self.hover = h;
                    if matches!(h, Some(Hit::Seg(_))) {
                        self.sel = None;
                    }
                    self.dirty = true;
                }
                if self.mouse.is_none_or(|(mx, my)| (mx - x).abs() + (my - y).abs() > 6.0) {
                    self.mouse = Some((x, y));
                    self.dirty = true;
                }
                (Some(LRESULT(0)), false, None)
            }
            WM_MOUSE_LEAVE => {
                self.tracking = false;
                self.hover = None;
                self.press = None;
                self.mouse = None;
                self.dirty = true;
                (Some(LRESULT(0)), false, None)
            }
            WM_LBUTTONDOWN => {
                let (x, y) = ptl();
                self.press = self.hit(x, y);
                self.dirty = true;
                (Some(LRESULT(0)), false, None)
            }
            WM_LBUTTONUP => {
                let (x, y) = ptl();
                let h = self.hit(x, y);
                let pressed = self.press.take();
                self.dirty = true;
                if h.is_none() && pressed.is_none() {
                    // Canto da janela fora do círculo: conta como clicar fora.
                    return (Some(LRESULT(0)), !matches!(self.state, State::Run { .. }), None);
                }
                if h != pressed {
                    return (Some(LRESULT(0)), false, None);
                }
                match (&self.state, h) {
                    (State::Choose, Some(Hit::Seg(i))) => {
                        let (close, shelf) = self.pick(i);
                        (Some(LRESULT(0)), close, shelf)
                    }
                    (State::Run { cancel: Some(cancel), .. }, Some(Hit::Center)) => {
                        cancel.store(true, Ordering::Release);
                        (Some(LRESULT(0)), false, None)
                    }
                    (State::Done { files, .. }, Some(Hit::Center)) => {
                        if let Some(f) = files.first() {
                            reveal(f);
                        }
                        (Some(LRESULT(0)), true, None)
                    }
                    (State::Fail { .. }, _) => (Some(LRESULT(0)), true, None),
                    _ => (Some(LRESULT(0)), false, None),
                }
            }
            WM_RBUTTONUP => (Some(LRESULT(0)), !matches!(self.state, State::Run { .. }), None),
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let n = self.items.len();
                let key = wp.0 as u32;
                const ESC: u32 = 0x1B;
                const ENTER: u32 = 0x0D;
                const SPACE: u32 = 0x20;
                const TAB: u32 = 0x09;
                const LEFT: u32 = 0x25;
                const UP: u32 = 0x26;
                const RIGHT: u32 = 0x27;
                const DOWN: u32 = 0x28;
                match key {
                    ESC => return (Some(LRESULT(0)), true, None),
                    LEFT | UP | RIGHT | DOWN | TAB if self.choosing() && n > 0 => {
                        let back = key == LEFT || key == UP;
                        let cur = self.sel.or(match self.hover {
                            Some(Hit::Seg(i)) => Some(i),
                            _ => None,
                        });
                        self.sel = Some(match cur {
                            None => 0,
                            Some(i) if back => (i + n - 1) % n,
                            Some(i) => (i + 1) % n,
                        });
                        self.dirty = true;
                    }
                    ENTER | SPACE => match &self.state {
                        State::Choose => {
                            if let Some(i) = self.sel {
                                let (close, shelf) = self.pick(i);
                                return (Some(LRESULT(0)), close, shelf);
                            }
                        }
                        State::Done { files, .. } => {
                            if let Some(f) = files.first() {
                                reveal(f);
                            }
                            return (Some(LRESULT(0)), true, None);
                        }
                        State::Fail { .. } => return (Some(LRESULT(0)), true, None),
                        State::Run { cancel, .. } => {
                            if let Some(cancel) = cancel {
                                cancel.store(true, Ordering::Release);
                                self.dirty = true;
                            }
                        }
                    },
                    k @ 0x31..=0x39 if self.choosing() => {
                        let i = (k - 0x31) as usize;
                        if i < n {
                            let (close, shelf) = self.pick(i);
                            return (Some(LRESULT(0)), close, shelf);
                        }
                    }
                    _ => {}
                }
                (Some(LRESULT(0)), false, None)
            }
            _ => (None, false, None),
        }
    }

    fn frame(&mut self, gpu: &Gpu, capture: Option<&Capture>, quality: Quality) -> windows_core::Result<()> {
        let s = self.s();
        let (wp, hp) = self.win.size_px();
        let shape = ShapeRect { x: 0.0, y: 0.0, w: wp, h: hp };
        let reduced = crate::appearance::reduced_motion();
        let k = if reduced { 1.0 } else { ease(self.opened.elapsed().as_secs_f32() / 0.18) };
        let opening = k < 1.0;
        let (cx, cy) = self.center();
        let (step, start) = (self.step(), self.start());
        let items = self.items.clone();
        let focus = match (self.hover, self.sel) {
            (Some(Hit::Seg(i)), _) => Some(i),
            (_, Some(i)) => Some(i),
            _ => None,
        };
        let press = match self.press {
            Some(Hit::Seg(i)) => Some(i),
            _ => None,
        };
        let center_hover = self.hover == Some(Hit::Center);
        let files = &self.files;
        let kind = {
            let k0 = vitral_convert::kind(&files[0]);
            if files.iter().all(|f| vitral_convert::kind(f) == k0) { k0 } else { Kind::Other }
        };
        let state = &self.state;
        let fm = &self.fmts;
        let cursor = self.mouse;
        let draw = |c0: &Ctx| {
            let c = Ctx { d2d: c0.d2d, brush: c0.brush, fonts: c0.fonts, scale: c0.scale, alpha: k };
            let c = &c;
            let factory = unsafe { c.d2d.GetFactory() };
            let Ok(factory) = factory else { return };
            let grow = 0.86 + 0.14 * k;
            let (r_in, r_out) = (R_IN * s * grow, R_OUT * s * grow);
            let running = !matches!(state, State::Choose);
            let light = crate::appearance::light();
            // Fatias.
            let gap = (3.0 * s) / ((r_in + r_out) / 2.0);
            for (i, it) in items.iter().enumerate() {
                let a0 = start + i as f32 * step + gap / 2.0;
                let a1 = start + (i + 1) as f32 * step - gap / 2.0;
                let on = focus == Some(i) && !running;
                let lift = if on { 4.0 * s } else { 0.0 };
                let Ok(g) = sector(&factory, cx, cy, r_in + 2.0 * s, r_out - 2.0 * s + lift, a0, a1) else { continue };
                if on {
                    c.accent(if press == Some(i) { 0.85 } else { 0.62 });
                } else if light {
                    c.color(0.0, 0.0, 0.0, if running { 0.04 } else { 0.07 });
                } else {
                    c.color(1.0, 1.0, 1.0, if running { 0.035 } else { 0.075 });
                }
                unsafe {
                    c.d2d.FillGeometry(&g, c.brush, None);
                }
                // Contorno do teclado.
                if self.sel == Some(i) && !running {
                    c.white(0.9);
                    unsafe {
                        c.d2d.DrawGeometry(&g, c.brush, 1.5 * s, None);
                    }
                }
                let m = (a0 + a1) / 2.0;
                let rm = (r_in + r_out) / 2.0 + lift / 2.0;
                let p = pt(cx, cy, rm, m);
                let arc_len = (a1 - a0) * rm;
                let bw = (arc_len * 0.92).min(84.0 * s);
                let alpha = if running { 0.35 } else { 0.95 };
                if on {
                    c.color(1.0, 1.0, 1.0, 1.0);
                } else {
                    c.white(alpha);
                }
                text::draw(c.d2d, &fm.icon, c.brush, item_icon(*it), rect(p.x - bw / 2.0, p.y - 21.0 * s, bw, 22.0 * s));
                text::draw(c.d2d, &fm.label, c.brush, item_label(*it), rect(p.x - bw / 2.0, p.y + 1.0 * s, bw, 18.0 * s));
                // Número do atalho (1–9), discreto.
                if i < 9 && !running && arc_len > 54.0 * s {
                    c.white(if on { 0.8 } else { 0.32 });
                    let q = pt(cx, cy, r_out - 13.0 * s + lift, m);
                    raw(c, &fm.small, &(i + 1).to_string(), rect(q.x - 8.0 * s, q.y - 8.0 * s, 16.0 * s, 16.0 * s));
                }
            }
            // Centro.
            let rc = R_CENTER * s * grow;
            let disc = D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: rc, radiusY: rc };
            if light {
                c.color(1.0, 1.0, 1.0, if center_hover && matches!(state, State::Done { .. }) { 0.55 } else { 0.35 });
            } else {
                c.color(0.0, 0.0, 0.0, if center_hover && matches!(state, State::Done { .. }) { 0.12 } else { 0.22 });
            }
            unsafe {
                c.d2d.FillEllipse(&disc, c.brush);
            }
            c.white(0.14);
            unsafe {
                c.d2d.DrawEllipse(&disc, c.brush, 1.0 * s, None);
            }
            let wbox = 124.0 * s;
            let left = cx - wbox / 2.0;
            match state {
                State::Choose => {
                    if let Some(i) = focus {
                        let it = items[i];
                        let big = match it {
                            Item::Conv(a) if !matches!(a, Action::Extract | Action::Ocr | Action::Shrink | Action::Fit(_)) => format!("→ {}", a.label()),
                            _ => vitral_core::i18n::tr(item_label(it)).to_string(),
                        };
                        c.white(1.0);
                        raw(c, &fm.badge, &big, rect(left, cy - 24.0 * s, wbox, 26.0 * s));
                        c.white(0.7);
                        unsafe {
                            let t = vitral_core::i18n::tr(item_hint(it));
                            let wide: Vec<u16> = t.encode_utf16().collect();
                            c.d2d.DrawText(&wide, &fm.wrap, &rect(left + 6.0 * s, cy + 4.0 * s, wbox - 12.0 * s, 34.0 * s), c.brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                        }
                    } else {
                        c.white(0.9);
                        text::draw(c.d2d, &fm.icon_big, c.brush, kind_icon(kind), rect(left, cy - 44.0 * s, wbox, 36.0 * s));
                        let badge = if files.len() == 1 {
                            match vitral_convert::kind(&files[0]) {
                                Kind::Folder => vitral_core::i18n::tr("Pasta").to_string(),
                                _ => files[0].extension().map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_default(),
                            }
                        } else {
                            vitral_core::i18n::tr(&format!("{} arquivos", files.len())).to_string()
                        };
                        c.white(1.0);
                        raw(c, &fm.badge, &badge, rect(left, cy - 6.0 * s, wbox, 24.0 * s));
                        c.white(0.6);
                        let name = if files.len() == 1 {
                            files[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
                        } else {
                            files.iter().filter_map(|f| f.file_name()).map(|n| n.to_string_lossy().into_owned()).collect::<Vec<_>>().join(", ")
                        };
                        raw(c, &fm.small, &name, rect(left + 8.0 * s, cy + 18.0 * s, wbox - 16.0 * s, 18.0 * s));
                    }
                }
                State::Run { progress, started, action, cancel, .. } => {
                    let p = progress_value(progress.load(Ordering::Relaxed)) as f32 / 1000.0;
                    let ring = rc - 5.0 * s;
                    c.white(0.12);
                    let full = D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: ring, radiusY: ring };
                    unsafe {
                        c.d2d.DrawEllipse(&full, c.brush, 4.0 * s, None);
                    }
                    c.accent(1.0);
                    let (a0, a1) = if p > 0.001 {
                        (-PI / 2.0, -PI / 2.0 + (TAU * p).min(TAU - 0.01))
                    } else {
                        // Sem porcentagem: um pedaço do anel gira.
                        let t = started.elapsed().as_secs_f32() * 4.0;
                        (t, t + 1.4)
                    };
                    if let Ok(g) = arc(&factory, cx, cy, ring, a0, a1) {
                        unsafe {
                            c.d2d.DrawGeometry(&g, c.brush, 4.0 * s, None);
                        }
                    }
                    c.white(1.0);
                    let big = if p > 0.001 { format!("{}%", (p * 100.0).round() as u32) } else { format!("→ {}", action.label()) };
                    raw(c, &fm.badge, &big, rect(left, cy - 16.0 * s, wbox, 24.0 * s));
                    c.white(0.65);
                    let status = match cancel {
                        Some(flag) if flag.load(Ordering::Acquire) => "Cancelando…",
                        Some(_) => "Cancelar",
                        None => "Convertendo…",
                    };
                    text::draw(c.d2d, &fm.small, c.brush, status, rect(left, cy + 10.0 * s, wbox, 18.0 * s));
                }
                State::Done { files: out, cancelled, .. } => {
                    c.accent(1.0);
                    let icon = if *cancelled { "\u{E711}" } else { "\u{E73E}" };
                    text::draw(c.d2d, &fm.icon_big, c.brush, icon, rect(left, cy - 46.0 * s, wbox, 36.0 * s));
                    c.white(1.0);
                    text::draw(c.d2d, &fm.badge, c.brush, if *cancelled { "Cancelado" } else { "Pronto" }, rect(left, cy - 8.0 * s, wbox, 24.0 * s));
                    c.white(0.65);
                    let name = out.first().and_then(|f| f.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    raw(c, &fm.small, &name, rect(left + 8.0 * s, cy + 15.0 * s, wbox - 16.0 * s, 16.0 * s));
                    c.white(if center_hover { 0.95 } else { 0.5 });
                    if !out.is_empty() {
                        text::draw(c.d2d, &fm.small, c.brush, "Clique para mostrar", rect(left, cy + 31.0 * s, wbox, 16.0 * s));
                    }
                }
                State::Fail { message } => {
                    c.color(1.0, 0.42, 0.38, 1.0);
                    text::draw(c.d2d, &fm.icon_big, c.brush, "\u{E783}", rect(left, cy - 50.0 * s, wbox, 34.0 * s));
                    c.white(0.92);
                    let t = vitral_core::i18n::tr(message);
                    let wide: Vec<u16> = t.encode_utf16().collect();
                    unsafe {
                        c.d2d.DrawText(&wide, &fm.wrap, &rect(left, cy - 12.0 * s, wbox, 58.0 * s), c.brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                }
            }
        };
        self.win.draw(gpu, capture, quality, shape, cursor, draw)?;
        // Anima só a abertura; o resto redesenha quando algo muda.
        self.dirty = opening;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_and_unpack_progress_roundtrip() {
        for (job, permille, want) in [(1, 0, 0), (42, 456, 456), (999_999, 1000, 1000), (7, 1500, 1000)] {
            assert_eq!(unpack_progress(pack_progress(job, permille)), (job, want));
        }
    }

    #[test]
    fn background_activation_recovers_progress_between_snapshot_and_post() {
        let progress = AtomicU32::new(0);
        assert!(!record_progress(&progress, 100));
        assert_eq!(progress_value(progress.load(Ordering::Relaxed)), 100);
        assert!(!record_progress(&progress, 210));
        assert_eq!(progress_value(progress.fetch_or(IN_BACKGROUND, Ordering::Relaxed)), 210);
        assert!(record_progress(&progress, 330));
        assert!(record_progress(&progress, 150));
        assert_eq!(progress_value(progress.load(Ordering::Relaxed)), 330);
    }

    #[test]
    fn completed_background_message_does_not_create_an_activity() {
        let done = Arc::new(AtomicBool::new(false));
        let info = crate::island::ConvProgress { job: 1, label: "PDF", verb: false, permille: 0 };
        assert_eq!(Background { info, done: done.clone() }.active(), Some(info));
        let queued = Background { info, done: done.clone() };
        done.store(true, Ordering::Release);
        assert_eq!(queued.active(), None);
    }

    #[test]
    fn progress_step_skips_indeterminate_and_completion() {
        assert_eq!(progress_step(0), 0);
        assert_eq!(progress_step(1), 1);
        assert_eq!(progress_step(450), 45);
        assert_eq!(progress_step(999), 99);
        assert_eq!(progress_step(1000), 0);
    }
}
