//! Piezas que hablan con Windows. La lógica que decide vive fuera (con tests); acá solo hay llamadas al sistema.

pub mod abrir;
pub mod atajo;
pub mod dibujo;
pub mod instalar;
pub mod no_molestar;
pub mod pipe;
pub mod popup;
pub mod presencia;
pub mod red;
pub mod toast;
pub mod ventana;

use crate::color::Rgb;
use std::path::PathBuf;
use windows::Win32::Foundation::{ERROR_SUCCESS, SYSTEMTIME};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RegGetValueW};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::core::w;

pub fn dir_temp() -> PathBuf {
    std::env::temp_dir().join("claude-notif")
}

/// Ruta de `%APPDATA%\claude-notif\ajustes.json`; None si Windows no define APPDATA.
pub fn ruta_preferencias() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("claude-notif").join("ajustes.json"))
}

/// Ruta de `%LOCALAPPDATA%\claude-notif\registro.jsonl`; None si Windows no define LOCALAPPDATA.
pub fn ruta_registro() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("claude-notif").join("registro.jsonl"))
}

/// Minutos que la hora local se adelanta (o atrasa, si es negativo) respecto de UTC, con el horario de verano de ahora.
/// Si Windows no lo dice, 0 (se lee como UTC).
pub fn offset_local_minutos() -> i64 {
    use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    // Los códigos que devuelve GetTimeZoneInformation: 0 sin horario de verano, 1 estándar, 2 verano.
    let mut zona = TIME_ZONE_INFORMATION::default();
    let sesgo = match unsafe { GetTimeZoneInformation(&mut zona) } {
        2 => zona.Bias + zona.DaylightBias,
        0 | 1 => zona.Bias + zona.StandardBias,
        _ => return 0,
    };
    -i64::from(sesgo)
}

/// Un exe sin consola imprime en la del proceso que lo lanzó (cmd, PowerShell), si la hay.
pub fn adjuntar_consola() {
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

pub fn hora_local() -> (u32, u32) {
    let t: SYSTEMTIME = unsafe { GetLocalTime() };
    (t.wHour as u32, t.wMinute as u32)
}

/// Tono claro del énfasis de Windows (el que usa Windows 11 en modo oscuro). Se relee en cada aviso.
pub fn enfasis() -> Rgb {
    let mut paleta = [0u8; 32];
    let mut largo = paleta.len() as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent"),
            w!("AccentPalette"),
            RRF_RT_REG_BINARY,
            None,
            Some(paleta.as_mut_ptr().cast()),
            Some(&mut largo),
        )
    };
    if r == ERROR_SUCCESS && largo >= 8 { Rgb(paleta[4], paleta[5], paleta[6]) } else { Rgb(0xF3, 0x80, 0x64) }
}

/// Marca stdin/stdout/stderr como no heredables antes de lanzar un proceso que vive más que nosotros.
pub fn no_heredar_stdio() {
    use windows::Win32::Foundation::{HANDLE_FLAG_INHERIT, HANDLE_FLAGS, SetHandleInformation};
    use windows::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
    for id in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        if let Ok(h) = unsafe { GetStdHandle(id) } {
            if !h.is_invalid() {
                let _ = unsafe { SetHandleInformation(h, HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0)) };
            }
        }
    }
}

/// Errores que no deben frenar nada pero sí poder diagnosticarse.
pub fn registrar_error(donde: &str, e: impl std::fmt::Display) {
    use std::io::Write;
    let dir = dir_temp();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("errores.log")) {
        let (h, m) = hora_local();
        let _ = writeln!(f, "{h:02}:{m:02} {donde}: {e}");
    }
}

pub fn ancho(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Las últimas `max` bytes de un archivo como texto (se descarta la primera línea si quedó partida al empezar en medio).
pub fn leer_cola(ruta: &str, max: u64) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut archivo = std::fs::File::open(ruta).ok()?;
    let largo = archivo.metadata().ok()?.len();
    let desde = largo.saturating_sub(max);
    let mut empieza_en_linea = true;
    if desde > 0 {
        // Si el byte anterior a la cola es un salto, la primera línea entra completa.
        archivo.seek(SeekFrom::Start(desde - 1)).ok()?;
        let mut anterior = [0u8; 1];
        archivo.read_exact(&mut anterior).ok()?;
        empieza_en_linea = anterior[0] == b'\n';
        archivo.seek(SeekFrom::Start(desde)).ok()?;
    }
    let mut bytes = Vec::with_capacity(max.min(largo) as usize);
    archivo.take(max).read_to_end(&mut bytes).ok()?;
    let mut texto = String::from_utf8_lossy(&bytes).into_owned();
    if !empieza_en_linea {
        if let Some(corte) = texto.find('\n') {
            texto.drain(..=corte);
        }
    }
    Some(texto)
}
