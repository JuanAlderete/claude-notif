//! `claude-notif.exe instalar`: hooks en ~/.claude/settings.json (con respaldo), remitente del Centro de
//! notificaciones y protocolo claude-notif:// en HKCU (sin admin), e ícono junto al exe.

use crate::ajustes::agregar_hooks;
use crate::plugin_opencode::{self, Accion};
use std::path::{Path, PathBuf};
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

/// Instala el plugin de opencode bajo `home` solo si existe `~/.config/opencode`. `None` = opencode no está instalado.
/// Escribe en un temporal sin extensión `.ts` (opencode carga todo `plugins/*.ts`) y lo renombra: nunca queda a medias.
fn instalar_plugin(home: &Path, exe: &str) -> Result<Option<(PathBuf, Accion)>, String> {
    if !plugin_opencode::carpeta_opencode(home).is_dir() {
        return Ok(None);
    }
    let nuevo = plugin_opencode::renderizar(plugin_opencode::PLUGIN, exe)?;
    let ruta = plugin_opencode::ruta_plugin(home);
    let existente = std::fs::read_to_string(&ruta).ok();
    let accion = plugin_opencode::decidir(existente.as_deref(), &nuevo);
    if accion != Accion::SinCambios {
        let carpeta = ruta.parent().ok_or("sin carpeta")?;
        std::fs::create_dir_all(carpeta).map_err(|e| format!("{}: {e}", carpeta.display()))?;
        let temporal = ruta.with_extension("ts.tmp");
        let escrito = std::fs::write(&temporal, &nuevo).and_then(|_| std::fs::rename(&temporal, &ruta));
        if let Err(e) = escrito {
            let _ = std::fs::remove_file(&temporal);
            return Err(format!("{}: {e}", ruta.display()));
        }
    }
    Ok(Some((ruta, accion)))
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

type ResultadoPlugin = Result<Option<(PathBuf, Accion)>, String>;

/// Sin `USERPROFILE` no hay opencode que cablear (se omite); un exe con ruta no Unicode no se puede escribir en el plugin.
fn plugin_para(home: Option<&str>, exe: Option<&str>) -> ResultadoPlugin {
    let Some(home) = home else { return Ok(None) };
    let exe = exe.ok_or("la ruta del exe no es Unicode válido; no se escribe un plugin que apunte a un exe inexistente")?;
    instalar_plugin(Path::new(home), exe)
}

/// Devuelve (es_error, línea a mostrar).
fn informe_plugin(r: ResultadoPlugin) -> (bool, String) {
    match r {
        Ok(None) => (false, "· opencode no está instalado, se omite el plugin".to_string()),
        Ok(Some((ruta, Accion::SinCambios))) => (false, format!("✓ Plugin de opencode ya estaba al día en {}", ruta.display())),
        Ok(Some((ruta, _))) => (false, format!("✓ Plugin de opencode instalado en {}", ruta.display())),
        Err(e) => (true, format!("✗ Plugin de opencode: {e}")),
    }
}

fn codigo_final(claude: i32, plugin: i32) -> i32 {
    claude.max(plugin)
}

/// Paso independiente de Claude Code: si falla se informa y el código de salida es 1.
fn instalar_plugin_opencode() -> i32 {
    let home = std::env::var("USERPROFILE").ok();
    let exe = std::env::current_exe().ok();
    let resultado = plugin_para(home.as_deref(), exe.as_deref().and_then(|e| e.to_str()));
    let (error, linea) = informe_plugin(resultado);
    if error {
        eprintln!("{linea}");
    } else {
        println!("{linea}");
    }
    i32::from(error)
}

fn instalar_claude() -> i32 {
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

pub fn instalar() -> i32 {
    super::adjuntar_consola();
    let claude = instalar_claude();
    codigo_final(claude, instalar_plugin_opencode())
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn home_temporal(nombre: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("claude-notif-test-instalar-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn con_opencode(home: &Path) {
        std::fs::create_dir_all(plugin_opencode::carpeta_opencode(home)).unwrap();
    }

    #[test]
    fn sin_userprofile_se_omite_el_plugin_sin_error() {
        assert_eq!(plugin_para(None, Some(r"C:\a\x.exe")), Ok(None));
    }

    #[test]
    fn exe_no_unicode_falla_con_mensaje_claro() {
        let home = home_temporal("nounicode");
        con_opencode(&home);
        let e = plugin_para(Some(home.to_str().unwrap()), None).unwrap_err();
        assert!(e.contains("Unicode"), "{e}");
        assert!(!plugin_opencode::ruta_plugin(&home).exists());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn el_codigo_final_es_el_peor_de_los_dos_pasos() {
        assert_eq!(codigo_final(0, 0), 0);
        assert_eq!(codigo_final(1, 0), 1);
        assert_eq!(codigo_final(0, 1), 1);
        assert_eq!(codigo_final(1, 1), 1);
    }

    #[test]
    fn informe_del_plugin_cubre_los_cuatro_resultados() {
        assert_eq!(informe_plugin(Ok(None)), (false, "· opencode no está instalado, se omite el plugin".to_string()));
        let r = PathBuf::from("p.ts");
        assert!(informe_plugin(Ok(Some((r.clone(), Accion::SinCambios)))).1.contains("ya estaba al día"));
        assert!(informe_plugin(Ok(Some((r, Accion::Crear)))).1.contains("instalado en"));
        assert_eq!(informe_plugin(Err("x".into())), (true, "✗ Plugin de opencode: x".to_string()));
    }

    #[test]
    fn sin_carpeta_de_opencode_no_escribe_nada() {
        let home = home_temporal("sin");
        assert_eq!(instalar_plugin(&home, r"C:\Apps\x.exe").unwrap(), None);
        assert!(!home.join(".config").exists());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn crea_el_plugin_con_la_ruta_del_exe_y_sin_temporal() {
        let home = home_temporal("crea");
        con_opencode(&home);
        let (ruta, accion) = instalar_plugin(&home, r"C:\Mis Apps\Ñandú\x.exe").unwrap().unwrap();
        assert_eq!(accion, Accion::Crear);
        assert_eq!(ruta, plugin_opencode::ruta_plugin(&home));
        let texto = std::fs::read_to_string(&ruta).unwrap();
        assert!(texto.contains("const EXE = \"C:/Mis Apps/Ñandú/x.exe\""));
        assert!(!texto.contains(plugin_opencode::MARCADOR));
        let nombres: Vec<_> = std::fs::read_dir(ruta.parent().unwrap()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(nombres.len(), 1, "solo el plugin, sin temporales: {nombres:?}");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn repetir_con_el_mismo_exe_no_reescribe() {
        let home = home_temporal("igual");
        con_opencode(&home);
        let (ruta, _) = instalar_plugin(&home, "C:/a/x.exe").unwrap().unwrap();
        let antes = std::fs::metadata(&ruta).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        let (_, accion) = instalar_plugin(&home, "C:/a/x.exe").unwrap().unwrap();
        assert_eq!(accion, Accion::SinCambios);
        assert_eq!(std::fs::metadata(&ruta).unwrap().modified().unwrap(), antes);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn cambiar_de_exe_actualiza_y_contenido_viejo_se_reemplaza() {
        let home = home_temporal("cambia");
        con_opencode(&home);
        instalar_plugin(&home, "C:/a/x.exe").unwrap();
        let (ruta, accion) = instalar_plugin(&home, "D:/b/y.exe").unwrap().unwrap();
        assert_eq!(accion, Accion::Actualizar);
        let texto = std::fs::read_to_string(&ruta).unwrap();
        assert!(texto.contains("D:/b/y.exe") && !texto.contains("C:/a/x.exe"));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn un_archivo_distinto_a_mano_se_pisa() {
        let home = home_temporal("mano");
        con_opencode(&home);
        let ruta = plugin_opencode::ruta_plugin(&home);
        std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
        std::fs::write(&ruta, "export default {}").unwrap();
        let (_, accion) = instalar_plugin(&home, "C:/a/x.exe").unwrap().unwrap();
        assert_eq!(accion, Accion::Actualizar);
        assert!(std::fs::read_to_string(&ruta).unwrap().contains("C:/a/x.exe"));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn si_plugins_es_un_archivo_falla_con_error_y_no_deja_temporales() {
        let home = home_temporal("bloqueado");
        con_opencode(&home);
        let carpeta = plugin_opencode::carpeta_opencode(&home);
        std::fs::write(carpeta.join("plugins"), "no soy una carpeta").unwrap();
        let e = instalar_plugin(&home, "C:/a/x.exe").unwrap_err();
        assert!(!e.is_empty());
        assert_eq!(std::fs::read_dir(&carpeta).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&home);
    }
}
