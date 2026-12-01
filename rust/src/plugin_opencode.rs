//! Plugin de opencode embebido en el exe: sustitución del marcador por la ruta del exe y decisión de instalar.
//! Solo lógica pura; el disco vive en `win/instalar.rs`.

use std::path::{Path, PathBuf};

pub const PLUGIN: &str = include_str!("../../opencode/claude-notif.ts");
pub const MARCADOR: &str = "__CLAUDE_NOTIF_EXE__";

#[derive(Debug, PartialEq, Eq)]
pub enum Accion {
    Crear,
    Actualizar,
    SinCambios,
}

/// Contenido de un literal de cadena JS entre comillas dobles: barras normales y sin caracteres que lo rompan.
pub fn escapar_js(ruta: &str) -> String {
    let mut s = String::with_capacity(ruta.len());
    for c in ruta.chars() {
        match c {
            '\\' => s.push('/'),
            '"' => s.push_str("\\\""),
            '\n' => s.push_str("\\n"),
            '\r' => s.push_str("\\r"),
            c if c.is_control() || c == '\u{2028}' || c == '\u{2029}' => s.push_str(&format!("\\u{:04x}", c as u32)),
            c => s.push(c),
        }
    }
    s
}

/// Plugin listo para escribir: el marcador (una sola vez) reemplazado por la ruta del exe.
pub fn renderizar(fuente: &str, exe: &str) -> Result<String, String> {
    match fuente.matches(MARCADOR).count() {
        1 => Ok(fuente.replacen(MARCADOR, &escapar_js(exe), 1)),
        n => Err(format!("el plugin trae el marcador {MARCADOR} {n} veces (debe ser 1)")),
    }
}

pub fn decidir(existente: Option<&str>, nuevo: &str) -> Accion {
    match existente {
        None => Accion::Crear,
        Some(actual) if actual == nuevo => Accion::SinCambios,
        Some(_) => Accion::Actualizar,
    }
}

/// Carpeta de opencode bajo el home; el plugin va dentro de `plugins/`.
pub fn carpeta_opencode(home: &Path) -> PathBuf {
    home.join(".config").join("opencode")
}

pub fn ruta_plugin(home: &Path) -> PathBuf {
    carpeta_opencode(home).join("plugins").join("claude-notif.ts")
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn el_plugin_embebido_trae_el_marcador_una_sola_vez() {
        assert_eq!(PLUGIN.matches(MARCADOR).count(), 1);
    }

    #[test]
    fn escapa_barras_invertidas_como_barras_normales() {
        assert_eq!(escapar_js(r"C:\Users\Mulinho\claude-notif.exe"), "C:/Users/Mulinho/claude-notif.exe");
    }

    #[test]
    fn escapa_comillas_y_saltos_de_linea() {
        assert_eq!(escapar_js("a\"b\nc\rd"), r#"a\"b\nc\rd"#);
    }

    #[test]
    fn escapa_separadores_de_linea_unicode_y_controles() {
        assert_eq!(escapar_js("a\u{2028}b\u{2029}c\u{1}"), r"a\u2028b\u2029c\u0001");
    }

    #[test]
    fn conserva_espacios_y_unicode() {
        assert_eq!(escapar_js(r"C:\Users\Ñandú Pérez\Mis Apps\x.exe"), "C:/Users/Ñandú Pérez/Mis Apps/x.exe");
    }

    #[test]
    fn renderizar_reemplaza_el_marcador() {
        let r = renderizar("const EXE = \"__CLAUDE_NOTIF_EXE__\"\n", r"C:\Apps\x.exe").unwrap();
        assert_eq!(r, "const EXE = \"C:/Apps/x.exe\"\n");
    }

    #[test]
    fn renderizar_una_ruta_con_comillas_no_rompe_el_literal() {
        let r = renderizar("const EXE = \"__CLAUDE_NOTIF_EXE__\"", r#"C:\a"b\x.exe"#).unwrap();
        assert_eq!(r, r#"const EXE = "C:/a\"b/x.exe""#);
    }

    #[test]
    fn renderizar_no_toca_el_resto_ni_re_expande_la_ruta() {
        let r = renderizar("a __CLAUDE_NOTIF_EXE__ b", "__CLAUDE_NOTIF_EXE__x").unwrap();
        assert_eq!(r, "a __CLAUDE_NOTIF_EXE__x b");
    }

    #[test]
    fn renderizar_falla_sin_marcador() {
        assert!(renderizar("const EXE = \"\"", "x.exe").is_err());
    }

    #[test]
    fn renderizar_falla_con_marcador_repetido() {
        assert!(renderizar("__CLAUDE_NOTIF_EXE__ __CLAUDE_NOTIF_EXE__", "x.exe").is_err());
    }

    #[test]
    fn el_plugin_real_se_renderiza_sin_dejar_marcador() {
        let r = renderizar(PLUGIN, r"C:\Apps\claude-notif.exe").unwrap();
        assert!(!r.contains(MARCADOR));
        assert!(r.contains("const EXE = \"C:/Apps/claude-notif.exe\""));
    }

    #[test]
    fn decidir_sin_archivo_crea() {
        assert_eq!(decidir(None, "x"), Accion::Crear);
    }

    #[test]
    fn decidir_contenido_igual_no_cambia() {
        assert_eq!(decidir(Some("x"), "x"), Accion::SinCambios);
    }

    #[test]
    fn decidir_contenido_distinto_actualiza() {
        assert_eq!(decidir(Some("viejo"), "nuevo"), Accion::Actualizar);
        assert_eq!(decidir(Some(""), "nuevo"), Accion::Actualizar);
    }

    #[test]
    fn rutas_bajo_el_home() {
        let home = Path::new(r"C:\Users\Ñandú Pérez");
        assert_eq!(carpeta_opencode(home), home.join(".config").join("opencode"));
        assert_eq!(ruta_plugin(home), home.join(".config").join("opencode").join("plugins").join("claude-notif.ts"));
    }
}
