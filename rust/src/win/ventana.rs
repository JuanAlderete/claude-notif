//! Ventanas de terminal: averiguar en cuál corre el chat (lo hace el hook) y traerla al frente (lo hace el clic).
//! La decisión vive en `origen::elegir`; acá solo se juntan las pistas del sistema.

use crate::origen::{self, Origen};
use std::collections::HashMap;
use windows::Win32::Foundation::{BOOL, CloseHandle, HWND, LPARAM};
use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole, FreeConsole, GetConsoleTitleW, GetConsoleWindow};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Input::KeyboardAndMouse::{KEYEVENTF_KEYUP, VK_MENU, keybd_event};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GA_ROOT, GW_OWNER, GetAncestor, GetForegroundWindow, GetWindow, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, SW_RESTORE, SetForegroundWindow, ShowWindow,
};

fn hwnd(v: i64) -> HWND {
    HWND(v as isize as _)
}

pub fn existe(h: i64) -> bool {
    unsafe { IsWindow(hwnd(h)).as_bool() }
}

pub fn titulo(h: i64) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(hwnd(h), &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// Procesos del sistema: pid -> (pid del padre, ejecutable).
fn procesos() -> HashMap<u32, (u32, String)> {
    let mut mapa = HashMap::new();
    unsafe {
        let Ok(foto) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return mapa };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut hay = Process32FirstW(foto, &mut e).is_ok();
        while hay {
            let largo = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            mapa.insert(e.th32ProcessID, (e.th32ParentProcessID, String::from_utf16_lossy(&e.szExeFile[..largo])));
            hay = Process32NextW(foto, &mut e).is_ok();
        }
        let _ = CloseHandle(foto);
    }
    mapa
}

/// Ventanas principales (visibles, sin dueño, con título) de cada proceso, en orden Z (la de más arriba primero).
fn ventanas_por_proceso() -> HashMap<u32, Vec<i64>> {
    unsafe extern "system" fn cada(h: HWND, lp: LPARAM) -> BOOL {
        unsafe {
            let mapa = &mut *(lp.0 as *mut HashMap<u32, Vec<i64>>);
            if IsWindowVisible(h).as_bool() && GetWindow(h, GW_OWNER).unwrap_or_default().is_invalid() && GetWindowTextLengthW(h) > 0 {
                let mut pid = 0u32;
                GetWindowThreadProcessId(h, Some(&mut pid));
                mapa.entry(pid).or_default().push(h.0 as isize as i64);
            }
            BOOL(1)
        }
    }
    let mut mapa: HashMap<u32, Vec<i64>> = HashMap::new();
    unsafe {
        let _ = EnumWindows(Some(cada), LPARAM(&mut mapa as *mut _ as isize));
    }
    mapa
}

/// La consola del proceso padre: con ConPTY (Windows Terminal) su ventana dueña es la terminal, y su título es
/// el de la pestaña del chat. Con conhost clásico la propia ventana de consola es la visible.
fn consola_del_padre() -> Option<(i64, String)> {
    unsafe {
        let _ = FreeConsole();
        AttachConsole(ATTACH_PARENT_PROCESS).ok()?;
        let cw = GetConsoleWindow();
        let mut buf = [0u16; 512];
        let n = GetConsoleTitleW(&mut buf) as usize;
        let _ = FreeConsole();
        if cw.is_invalid() {
            return None;
        }
        let dueno = GetWindow(cw, GW_OWNER).unwrap_or_default();
        let visible = if !dueno.is_invalid() && IsWindowVisible(dueno).as_bool() {
            dueno
        } else if IsWindowVisible(cw).as_bool() {
            cw
        } else {
            return None;
        };
        let raiz = GetAncestor(visible, GA_ROOT);
        Some((raiz.0 as isize as i64, String::from_utf16_lossy(&buf[..n.min(buf.len())])))
    }
}

/// `desde_pid`: el proceso del agente cuando avisa por su cuenta (opencode); None: se parte del padre del hook.
/// `titulo_esperado`: el título que el agente le puso a la ventana; se consulta solo si la consola y los padres no
/// alcanzan (en Git Bash, Cygwin no deja la cadena de padres llegar a mintty).
pub fn localizar(entrypoint: Option<&str>, desde_pid: Option<u32>, titulo_esperado: &dyn Fn() -> Option<String>) -> Origen {
    if entrypoint == Some("claude-vscode") {
        return Origen::Vscode;
    }
    let consola = consola_del_padre();
    let procs = procesos();
    let ventanas = ventanas_por_proceso();
    let ancestros = origen::cadena_de_padres(unsafe { GetCurrentProcessId() }, desde_pid, &procs, &ventanas);
    let terminales: Vec<i64> = procs
        .iter()
        .filter(|(_, (_, exe))| exe.eq_ignore_ascii_case("WindowsTerminal.exe"))
        .filter_map(|(p, _)| ventanas.get(p).and_then(|v| v.first().copied()))
        .collect();
    // Git Bash: la ventana es de mintty y ningún ancestro llega a ella; se busca por el título del agente. `elegir` lo
    // consulta antes que «la única Windows Terminal» y sólo si la consola y los padres no alcanzaron.
    let en_git_bash = origen::corre_en_git_bash(
        std::env::var("MSYSTEM").ok().as_deref(),
        std::env::var("TERM_PROGRAM").ok().as_deref(),
    );
    let git_bash = || {
        let mintty = ventanas_con("mintty.exe", &procs, &ventanas);
        origen::elegir_mintty(&mintty, titulo_esperado().as_deref(), en_git_bash)
    };
    origen::elegir(entrypoint, consola, &ancestros, &terminales, &git_bash)
}

/// Ventanas principales de todos los procesos con ese ejecutable, con su título.
pub fn ventanas_de(exe: &str) -> Vec<(i64, String)> {
    ventanas_con(exe, &procesos(), &ventanas_por_proceso())
}

/// Lo mismo, sobre un escaneo ya hecho: `localizar` no paga un segundo recorrido de procesos y ventanas.
fn ventanas_con(exe: &str, procs: &HashMap<u32, (u32, String)>, ventanas: &HashMap<u32, Vec<i64>>) -> Vec<(i64, String)> {
    procs
        .iter()
        .filter(|(_, (_, e))| e.eq_ignore_ascii_case(exe))
        .flat_map(|(p, _)| ventanas.get(p).cloned().unwrap_or_default())
        .map(|h| (h, titulo(h)))
        .collect()
}

/// ¿La pestaña del chat es la que estás mirando? Sin título conocido no se puede saber: se avisa igual.
pub fn esta_al_frente(h: i64, titulo_chat: &str) -> bool {
    unsafe {
        let frente = GetAncestor(GetForegroundWindow(), GA_ROOT);
        frente.0 as isize as i64 == h && origen::mismo_titulo(&titulo(h), titulo_chat)
    }
}

/// Trae la ventana al frente. Se llama justo después del clic del usuario, que habilita SetForegroundWindow.
pub fn enfocar(h: i64) -> bool {
    let v = hwnd(h);
    unsafe {
        if !IsWindow(v).as_bool() {
            return false;
        }
        if IsIconic(v).as_bool() {
            let _ = ShowWindow(v, SW_RESTORE);
        }
        if SetForegroundWindow(v).as_bool() && GetForegroundWindow() == v {
            return true;
        }
        // Respaldo conocido: un Alt sintético habilita el cambio de primer plano.
        keybd_event(VK_MENU.0 as u8, 0, Default::default(), 0);
        keybd_event(VK_MENU.0 as u8, 0, KEYEVENTF_KEYUP, 0);
        SetForegroundWindow(v).as_bool()
    }
}
