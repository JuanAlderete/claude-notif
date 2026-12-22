//! Trae al frente la ventana de VS Code del proyecto y, si el chat es de la extensión, abre esa sesión.

use crate::origen::Origen;
use crate::uri::Destino;
use std::path::{Path, PathBuf};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow, SW_SHOWNORMAL};
use windows::core::{PCWSTR, w};

fn code_exe() -> Option<PathBuf> {
    let desde_path = std::env::var_os("PATH").and_then(|p| {
        std::env::split_paths(&p).find_map(|dir| {
            let cmd = dir.join("code.cmd");
            cmd.is_file().then(|| dir.parent().map(|d| d.join("Code.exe"))).flatten()
        })
    });
    let candidatos = [
        desde_path,
        std::env::var_os("LOCALAPPDATA").map(|d| Path::new(&d).join(r"Programs\Microsoft VS Code\Code.exe")),
        std::env::var_os("ProgramFiles").map(|d| Path::new(&d).join(r"Microsoft VS Code\Code.exe")),
    ];
    candidatos.into_iter().flatten().find(|p| p.is_file())
}

/// Lleva al usuario al chat: la terminal donde corre, o la ventana de VS Code del proyecto.
/// Sin origen conocido no abre nada (antes abría VS Code aunque el chat fuera de una terminal).
pub fn abrir(d: &Destino) {
    match d.origen {
        Origen::Ventana { hwnd, .. } => {
            super::ventana::enfocar(hwnd);
        }
        Origen::Vscode => abrir_vscode(d),
        Origen::Delta { ref hilo } => abrir_delta(hilo),
        Origen::Ninguno => {}
    }
}

/// Delta registra el protocolo `delta://`: el enlace de un hilo trae la app al frente en ese chat.
/// El id se valida acá también (no solo en `uri::leer`): nunca llega a ShellExecute algo que no sea `[A-Za-z0-9_-]`.
fn abrir_delta(hilo: &str) {
    if !crate::origen::hilo_valido(hilo) {
        return;
    }
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    abrir_enlace(&format!("delta://thread/{hilo}"));
}

/// Le pasa un enlace de protocolo (`vscode://`, `delta://`) a Windows, que lo entrega a la app registrada.
fn abrir_enlace(enlace: &str) {
    let uri = super::ancho(enlace);
    unsafe {
        ShellExecuteW(None, w!("open"), PCWSTR(uri.as_ptr()), None, None, SW_SHOWNORMAL);
    }
}

fn abrir_vscode(d: &Destino) {
    // Se valida acá también (no solo en uri::leer): el clic del popup arma el Destino directo desde el aviso.
    // Rutas de red nunca: is_dir() sobre "\\servidor\x" ya conecta por SMB.
    if !crate::uri::ruta_local_valida(&d.cwd) {
        return;
    }
    let (proyecto, raiz, worktree) = crate::aviso::ubicar_con(&d.cwd, &|r| std::fs::read_to_string(r).ok());
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    // La ventana que ya tiene el proyecto abierto: se enfoca directo (lanzar Code.exe con la carpeta de un worktree
    // abría una ventana nueva).
    let abiertas = super::ventana::ventanas_de("Code.exe");
    if let Some(h) = crate::foco::ventana_vscode(&abiertas, &[worktree.as_str(), proyecto.as_str()]) {
        super::ventana::enfocar(h);
        abrir_chat(d, 300);
        return;
    }
    let carpeta = Path::new(&raiz);
    if !carpeta.is_dir() {
        return;
    }
    let Some(exe) = code_exe() else { return };
    // Code.exe directo con la ruta como argumento (no pasa por cmd): VS Code enfoca la ventana que ya tiene esa carpeta.
    // Si VS Code no estaba abierto, arranca como hijo nuestro: que no herede el entorno de la sesión de Claude Code.
    let mut cmd = std::process::Command::new(exe);
    cmd.arg(carpeta);
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().to_ascii_uppercase().starts_with("CLAUDE") {
            cmd.env_remove(k);
        }
    }
    if cmd.spawn().is_err() {
        return;
    }
    abrir_chat(d, 800);
}

/// Abre la sesión en la extensión, en la ventana que acaba de quedar al frente.
fn abrir_chat(d: &Destino, espera_ms: u64) {
    if d.chat && crate::aviso::sesion_valida(&d.sesion) {
        std::thread::sleep(std::time::Duration::from_millis(espera_ms));
        abrir_enlace(&format!("vscode://anthropic.claude-code/open?session={}", d.sesion));
    }
}

/// ¿Tiene sentido llevar a la persona a ese destino? Una terminal cuya ventana se cerró ya no existe; sin origen no hay a dónde ir.
/// VS Code siempre cuenta: si la ventana del proyecto no está, `abrir` la abre.
pub fn destino_vivo(d: &Destino) -> bool {
    match d.origen {
        Origen::Ventana { hwnd, .. } => super::ventana::existe(hwnd),
        Origen::Vscode | Origen::Delta { .. } => true,
        Origen::Ninguno => false,
    }
}
