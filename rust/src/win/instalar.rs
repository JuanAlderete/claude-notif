//! `claude-notif.exe instalar`: hooks en ~/.claude/settings.json (con respaldo), remitente del Centro de
//! notificaciones y protocolo claude-notif:// en HKCU (sin admin), e ícono junto al exe.

use crate::ajustes::agregar_hooks;
use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey, RegCreateKeyExW, RegSetValueExW};
use windows::core::PCWSTR;

const ICONO: &[u8] = include_bytes!("../../../icono.png");

fn poner(clave: &str, nombre: Option<&str>, valor: &str) -> Result<(), String> {
    let clave_w = super::ancho(clave);
    let nombre_w = nombre.map(super::ancho);
    let datos: Vec<u8> = super::ancho(valor).iter().flat_map(|u| u.to_le_bytes()).collect();
    unsafe {
        let mut h = HKEY::default();
        RegCreateKeyExW(HKEY_CURRENT_USER, PCWSTR(clave_w.as_ptr()), 0, None, REG_OPTION_NON_VOLATILE, KEY_WRITE, None, &mut h, None)
            .ok()
            .map_err(|e| format!("{clave}: {e}"))?;
        let r = RegSetValueExW(h, nombre_w.as_ref().map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr())), 0, REG_SZ, Some(&datos));
        let _ = RegCloseKey(h);
        r.ok().map_err(|e| format!("{clave}\\{}: {e}", nombre.unwrap_or("(predeterminado)")))
    }
}

fn pasos() -> Result<Vec<String>, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe.parent().ok_or("sin carpeta")?;
    let exe_txt = exe.to_string_lossy().to_string();
    let mut hecho = vec![];

    let icono = dir.join("icono.png");
    std::fs::write(&icono, ICONO).map_err(|e| format!("icono: {e}"))?;
    poner(r"Software\Classes\AppUserModelId\Claude.Notificaciones", Some("DisplayName"), "Claude Code")?;
    poner(r"Software\Classes\AppUserModelId\Claude.Notificaciones", Some("IconUri"), &icono.to_string_lossy())?;
    hecho.push("Remitente \"Claude Code\" del Centro de notificaciones registrado".to_string());

    poner(r"Software\Classes\claude-notif", None, "URL:Claude Notificaciones")?;
    poner(r"Software\Classes\claude-notif", Some("URL Protocol"), "")?;
    poner(r"Software\Classes\claude-notif\shell\open\command", None, &format!("\"{exe_txt}\" abrir \"%1\""))?;
    hecho.push("Protocolo claude-notif:// registrado".to_string());

    let home = std::env::var("USERPROFILE").map_err(|e| e.to_string())?;
    let ruta = std::path::Path::new(&home).join(".claude").join("settings.json");
    let crudo = std::fs::read_to_string(&ruta).map_err(|e| format!("{}: {e}", ruta.display()))?;
    let settings: serde_json::Value = serde_json::from_str(&crudo).map_err(|e| format!("settings.json no es JSON válido: {e}"))?;
    let comando = format!("\"{}\" hook", exe_txt.replace('\\', "/"));
    let nuevo = agregar_hooks(&settings, &comando)?;
    if nuevo != settings {
        let respaldo = ruta.with_extension("json.antes-notificaciones.bak");
        std::fs::copy(&ruta, &respaldo).map_err(|e| format!("respaldo: {e}"))?;
        let texto = serde_json::to_string_pretty(&nuevo).map_err(|e| e.to_string())? + "\n";
        std::fs::write(&ruta, texto).map_err(|e| format!("{}: {e}", ruta.display()))?;
        hecho.push(format!("Hooks Stop, Notification y PermissionRequest agregados a {} (respaldo: {})", ruta.display(), respaldo.display()));
    } else {
        hecho.push("Los hooks ya estaban en settings.json".to_string());
    }
    Ok(hecho)
}

pub fn instalar() -> i32 {
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
    match pasos() {
        Ok(hecho) => {
            for h in hecho {
                println!("✓ {h}");
            }
            0
        }
        Err(e) => {
            eprintln!("✗ {e}");
            1
        }
    }
}
