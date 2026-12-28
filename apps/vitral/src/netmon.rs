//! Monitor de internet: o Windows avisa quando a conexão cai ou volta (sem tráfego e sem
//! verificar de tempos em tempos). Ligado só se a pessoa quiser.
//!
//! As duas funções de rede são buscadas na hora: o LiberNT ainda não tem, e ligadas direto ao
//! programa elas impediam o VitralNT inteiro de abrir. Sem elas, só este monitor fica sem uso.

use std::sync::atomic::{AtomicIsize, Ordering};

use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::NetworkManagement::IpHelper::CancelMibChangeNotify2;
use windows::Win32::Networking::WinSock::NL_NETWORK_CONNECTIVITY_HINT;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};
use windows_core::{PCSTR, s, w};

/// Para o app: `wparam` = nível (1 sem rede, 2 só rede local, 3 internet, 4 internet limitada),
/// `lparam` = 1 se a conexão é tarifada (dados móveis).
pub const WM_APP_NET: u32 = WM_APP + 63;

static TARGET: AtomicIsize = AtomicIsize::new(0);
static HANDLE_: AtomicIsize = AtomicIsize::new(0);

type Changed = unsafe extern "system" fn(*const core::ffi::c_void, NL_NETWORK_CONNECTIVITY_HINT);
type GetHint = unsafe extern "system" fn(*mut NL_NETWORK_CONNECTIVITY_HINT) -> u32;
type NotifyHint = unsafe extern "system" fn(Changed, *const core::ffi::c_void, u8, *mut HANDLE) -> u32;

/// Função da `iphlpapi.dll` (já carregada com o programa), se este sistema tiver.
fn find(name: PCSTR) -> Option<unsafe extern "system" fn() -> isize> {
    unsafe { GetProcAddress(GetModuleHandleW(w!("iphlpapi.dll")).ok()?, name) }
}

/// O estado de agora: (nível, tarifada).
pub fn status() -> (i32, bool) {
    let Some(f) = find(s!("GetNetworkConnectivityHint")) else { return (0, false) };
    let mut h = NL_NETWORK_CONNECTIVITY_HINT::default();
    unsafe {
        let f: GetHint = std::mem::transmute(f);
        if f(&mut h) != ERROR_SUCCESS.0 {
            return (0, false);
        }
    }
    (h.ConnectivityLevel.0, h.ConnectivityCost.0 >= 2)
}

pub fn describe(level: i32) -> &'static str {
    match level {
        3 => "Conectado à internet",
        4 => "Internet limitada (talvez precise entrar na página do Wi-Fi)",
        2 => "Só rede local, sem internet",
        1 => "Sem rede",
        _ => "Conexão desconhecida",
    }
}

unsafe extern "system" fn changed(_ctx: *const core::ffi::c_void, hint: NL_NETWORK_CONNECTIVITY_HINT) {
    unsafe {
        let _ = PostMessageW(
            Some(HWND(TARGET.load(Ordering::Relaxed) as *mut _)),
            WM_APP_NET,
            WPARAM(hint.ConnectivityLevel.0 as usize),
            LPARAM((hint.ConnectivityCost.0 >= 2) as isize),
        );
    }
}

pub fn start(target: HWND) {
    if HANDLE_.load(Ordering::Relaxed) != 0 {
        return;
    }
    let Some(f) = find(s!("NotifyNetworkConnectivityHintChange")) else {
        log::warn!("monitor de internet indisponível: este sistema não avisa quando a conexão muda");
        return;
    };
    TARGET.store(target.0 as isize, Ordering::Relaxed);
    let mut h = HANDLE::default();
    unsafe {
        let f: NotifyHint = std::mem::transmute(f);
        if f(changed, std::ptr::null(), 0, &mut h) == ERROR_SUCCESS.0 {
            HANDLE_.store(h.0 as isize, Ordering::Relaxed);
            log::info!("monitor de internet ligado");
        }
    }
}

pub fn stop() {
    let h = HANDLE_.swap(0, Ordering::Relaxed);
    if h != 0 {
        unsafe {
            let _ = CancelMibChangeNotify2(HANDLE(h as *mut _));
        }
    }
}
