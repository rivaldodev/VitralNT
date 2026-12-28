//! Medição do próprio processo: memória privada (Private Working Set) e CPU.
//!
//! Private Working Set = páginas físicas do processo que não são compartilhadas
//! com outros processos. É o número que o Gerenciador de Tarefas mostra em
//! "Memória" e o que as metas do projeto usam.

use std::time::Instant;

use windows::Win32::Foundation::{FILETIME, HANDLE};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2};
use windows::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

#[derive(Clone, Copy, Debug, Default)]
pub struct MemorySnapshot {
    /// Memória privada residente (o número das metas).
    pub private_working_set: u64,
    /// Working set total (inclui DLLs compartilhadas).
    pub working_set: u64,
    /// Memória comprometida privada (commit).
    pub private_commit: u64,
}

/// Lê a memória do processo atual. `private_working_set` vem de
/// `PROCESS_MEMORY_COUNTERS_EX2` (Win 10 21H2+ / Win 11). No LiberNT esse campo volta 0:
/// aí vem da consulta direta ao núcleo. Em sistemas mais antigos fica 0 e só os outros
/// campos são preenchidos.
pub fn memory() -> MemorySnapshot {
    unsafe {
        let mut c = PROCESS_MEMORY_COUNTERS_EX2 {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
            ..Default::default()
        };
        let ok = GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut c as *mut _ as *mut _,
            c.cb,
        )
        .is_ok();
        if !ok {
            return MemorySnapshot::default();
        }
        MemorySnapshot {
            private_working_set: if c.PrivateWorkingSetSize != 0 { c.PrivateWorkingSetSize as u64 } else { private_working_set_nt() },
            working_set: c.WorkingSetSize as u64,
            private_commit: c.PrivateUsage as u64,
        }
    }
}

/// Memória privada residente pela `NtQueryInformationProcess(ProcessVmCounters)`, com a
/// estrutura `VM_COUNTERS_EX2`. 0 se o sistema não conhece essa versão dela.
fn private_working_set_nt() -> u64 {
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQueryInformationProcess(process: HANDLE, class: i32, info: *mut std::ffi::c_void, len: u32, ret: *mut u32) -> i32;
    }
    const PROCESS_VM_COUNTERS: i32 = 3;
    // 14 campos do tamanho de um ponteiro; o 13º é PrivateWorkingSetSize.
    let mut v = [0usize; 14];
    let st = unsafe { NtQueryInformationProcess(GetCurrentProcess(), PROCESS_VM_COUNTERS, v.as_mut_ptr() as *mut _, std::mem::size_of_val(&v) as u32, std::ptr::null_mut()) };
    if st >= 0 { v[12] as u64 } else { 0 }
}

fn ft(f: FILETIME) -> u64 {
    ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
}

fn process_cpu_100ns() -> u64 {
    unsafe {
        let (mut c, mut e, mut k, mut u) = Default::default();
        if GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u).is_err() {
            return 0;
        }
        ft(k) + ft(u)
    }
}

fn cpu_count() -> u32 {
    let mut si = SYSTEM_INFO::default();
    unsafe { GetSystemInfo(&mut si) };
    si.dwNumberOfProcessors.max(1)
}

/// Mede o uso de CPU do processo entre duas chamadas de `sample()`,
/// em % do total da máquina (igual ao Gerenciador de Tarefas).
pub struct CpuMeter {
    last_cpu: u64,
    last_wall: Instant,
    cores: u32,
}

impl Default for CpuMeter {
    fn default() -> Self {
        Self::new()
    }
}

impl CpuMeter {
    pub fn new() -> Self {
        Self { last_cpu: process_cpu_100ns(), last_wall: Instant::now(), cores: cpu_count() }
    }

    pub fn sample(&mut self) -> f64 {
        let cpu = process_cpu_100ns();
        let now = Instant::now();
        let wall_100ns = now.duration_since(self.last_wall).as_nanos() as f64 / 100.0;
        let used = cpu.saturating_sub(self.last_cpu) as f64;
        self.last_cpu = cpu;
        self.last_wall = now;
        if wall_100ns <= 0.0 {
            return 0.0;
        }
        used / wall_100ns / self.cores as f64 * 100.0
    }
}
