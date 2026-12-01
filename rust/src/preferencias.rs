//! Preferencias de la persona: `%APPDATA%\claude-notif\ajustes.json`. Nunca falla: lo que no sirve vuelve a su valor por defecto.
//! (No confundir con `ajustes.rs`, que mete los hooks en el settings.json de Claude Code.)

use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preferencias {
    pub min_turno_segundos: u64,
    pub permiso_espera_segundos: u64,
    pub ausente_minutos: u64,
    pub sin_atender_minutos: u64,
    pub atajo: String,
    pub cola_termino_minutos: u64,
    /// None: se usa `~/.claude/ntfy-topico.txt`.
    pub ntfy_topico: Option<String>,
    pub registro_dias: u64,
    /// Servidor ntfy; cambiarlo sirve para un servidor propio (y para probar contra uno local).
    pub ntfy_servidor: String,
}

impl Default for Preferencias {
    fn default() -> Self {
        Preferencias {
            min_turno_segundos: 30,
            permiso_espera_segundos: 300,
            ausente_minutos: 5,
            sin_atender_minutos: 5,
            atajo: "Ctrl+Alt+C".into(),
            cola_termino_minutos: 30,
            ntfy_topico: None,
            registro_dias: 90,
            ntfy_servidor: "https://ntfy.sh".into(),
        }
    }
}

/// Entero no negativo que entra en u32; lo demás es inválido.
fn numero(raiz: &Value, clave: &str, por_defecto: u64) -> u64 {
    raiz.get(clave).and_then(Value::as_u64).filter(|n| *n <= u32::MAX as u64).unwrap_or(por_defecto)
}

fn texto_no_vacio(raiz: &Value, clave: &str) -> Option<String> {
    raiz.get(clave).and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty()).map(str::to_string)
}

/// Lee el contenido del archivo. Cada campo inválido cae a su propio valor por defecto.
pub fn desde_json(crudo: &str) -> Preferencias {
    let d = Preferencias::default();
    let Ok(raiz) = serde_json::from_str::<Value>(crudo.trim_start_matches('\u{feff}')) else { return d };
    Preferencias {
        min_turno_segundos: numero(&raiz, "min_turno_segundos", d.min_turno_segundos),
        permiso_espera_segundos: numero(&raiz, "permiso_espera_segundos", d.permiso_espera_segundos),
        ausente_minutos: numero(&raiz, "ausente_minutos", d.ausente_minutos),
        sin_atender_minutos: numero(&raiz, "sin_atender_minutos", d.sin_atender_minutos),
        atajo: texto_no_vacio(&raiz, "atajo").unwrap_or(d.atajo),
        cola_termino_minutos: numero(&raiz, "cola_termino_minutos", d.cola_termino_minutos),
        ntfy_topico: texto_no_vacio(&raiz, "ntfy_topico"),
        registro_dias: numero(&raiz, "registro_dias", d.registro_dias),
        ntfy_servidor: texto_no_vacio(&raiz, "ntfy_servidor").unwrap_or(d.ntfy_servidor),
    }
}

/// Carga con el lector inyectado (el archivo real lo lee `main`). Sin archivo: defaults.
pub fn cargar(leer: &dyn Fn() -> Option<String>) -> Preferencias {
    leer().map(|crudo| desde_json(&crudo)).unwrap_or_default()
}

// Modos de falla:
// - Archivo ausente o ilegible, vacío, solo BOM, JSON roto, raíz que no es objeto -> todos los defaults.
// - Campo con tipo incorrecto (string, null, bool, float, lista), negativo o más grande que u32 -> el default de ese campo.
// - Un campo roto no arrastra a los demás.
// - Borde: 0 es válido (desactiva el filtro de turnos cortos); u32::MAX válido, u32::MAX + 1 no.
// - Atajo vacío -> default; tópico vacío o en blanco -> None; servidor vacío o con otro tipo -> https://ntfy.sh (que la URL sirva lo decide `servidor`).
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn los_defaults_son_los_documentados() {
        let d = Preferencias::default();
        assert_eq!(
            (d.min_turno_segundos, d.permiso_espera_segundos, d.ausente_minutos, d.sin_atender_minutos, d.cola_termino_minutos, d.registro_dias),
            (30, 300, 5, 5, 30, 90)
        );
        assert_eq!((d.atajo.as_str(), d.ntfy_topico, d.ntfy_servidor.as_str()), ("Ctrl+Alt+C", None, "https://ntfy.sh"));
    }

    #[test]
    fn lee_todos_los_campos() {
        let p = desde_json(
            r#"{"min_turno_segundos":12,"permiso_espera_segundos":60,"ausente_minutos":2,"sin_atender_minutos":3,
                "atajo":"Ctrl+Shift+N","cola_termino_minutos":10,"ntfy_topico":"mi-topico","registro_dias":7,"ntfy_servidor":"http://127.0.0.1:9"}"#,
        );
        assert_eq!(
            p,
            Preferencias {
                min_turno_segundos: 12,
                permiso_espera_segundos: 60,
                ausente_minutos: 2,
                sin_atender_minutos: 3,
                atajo: "Ctrl+Shift+N".into(),
                cola_termino_minutos: 10,
                ntfy_topico: Some("mi-topico".into()),
                registro_dias: 7,
                ntfy_servidor: "http://127.0.0.1:9".into(),
            }
        );
        assert_eq!(desde_json(r#"{"min_turno_segundos":45}"#).min_turno_segundos, 45);
    }

    #[test]
    fn lo_que_falta_queda_en_su_default() {
        let p = desde_json(r#"{"min_turno_segundos":5}"#);
        assert_eq!(p, Preferencias { min_turno_segundos: 5, ..Preferencias::default() });
        assert_eq!(desde_json("{}"), Preferencias::default());
    }

    #[test]
    fn entrada_inservible_da_todos_los_defaults() {
        for crudo in ["", "   ", "\u{feff}", "{roto", "[]", "null", "42", "\"hola\"", "{\"min_turno_segundos\":"] {
            assert_eq!(desde_json(crudo), Preferencias::default(), "{crudo:?}");
        }
    }

    #[test]
    fn tolera_bom_al_principio() {
        assert_eq!(desde_json("\u{feff}{\"min_turno_segundos\":8}").min_turno_segundos, 8);
    }

    #[test]
    fn un_campo_con_tipo_incorrecto_vuelve_a_su_default_sin_afectar_a_los_demas() {
        for malo in [r#""diez""#, "null", "true", "4.5", "[1]", "{}", "-1", "1e3"] {
            let p = desde_json(&format!(r#"{{"min_turno_segundos":{malo},"ausente_minutos":9}}"#));
            assert_eq!(p.min_turno_segundos, 30, "{malo}");
            assert_eq!(p.ausente_minutos, 9, "{malo}");
        }
    }

    #[test]
    fn cada_campo_numerico_cae_a_su_propio_default() {
        let p = desde_json(
            r#"{"min_turno_segundos":"x","permiso_espera_segundos":"x","ausente_minutos":"x","sin_atender_minutos":"x","cola_termino_minutos":"x","registro_dias":"x","atajo":5,"ntfy_servidor":5}"#,
        );
        assert_eq!(p, Preferencias::default());
    }

    #[test]
    fn bordes_numericos() {
        assert_eq!(desde_json(r#"{"min_turno_segundos":0}"#).min_turno_segundos, 0);
        assert_eq!(desde_json(r#"{"min_turno_segundos":4294967295}"#).min_turno_segundos, u32::MAX as u64);
        assert_eq!(desde_json(r#"{"min_turno_segundos":4294967296}"#).min_turno_segundos, 30);
        assert_eq!(desde_json(r#"{"min_turno_segundos":99999999999999999999999}"#).min_turno_segundos, 30);
    }

    #[test]
    fn atajo_y_topico_vacios_se_descartan() {
        let p = desde_json(r#"{"atajo":"","ntfy_topico":""}"#);
        assert_eq!((p.atajo.as_str(), p.ntfy_topico), ("Ctrl+Alt+C", None));
        let q = desde_json(r#"{"atajo":"   ","ntfy_topico":"  "}"#);
        assert_eq!((q.atajo.as_str(), q.ntfy_topico), ("Ctrl+Alt+C", None));
        assert_eq!(desde_json(r#"{"ntfy_topico":7}"#).ntfy_topico, None);
        assert_eq!(desde_json(r#"{"ntfy_topico":null}"#).ntfy_topico, None);
        assert_eq!(desde_json(r#"{"ntfy_topico":" abc "}"#).ntfy_topico, Some("abc".into()));
    }

    #[test]
    fn cargar_usa_el_lector_y_sin_archivo_da_defaults() {
        assert_eq!(cargar(&|| Some(r#"{"registro_dias":3}"#.into())).registro_dias, 3);
        assert_eq!(cargar(&|| None), Preferencias::default());
        assert_eq!(cargar(&|| Some("{roto".into())), Preferencias::default());
    }

    #[test]
    fn el_servidor_ntfy_se_lee_se_recorta_y_vuelve_a_ntfy_sh_si_no_sirve() {
        assert_eq!(desde_json(r#"{"ntfy_servidor":" http://127.0.0.1:8080 "}"#).ntfy_servidor, "http://127.0.0.1:8080");
        for malo in [r#""""#, r#""   ""#, "7", "null", "[]", "true"] {
            assert_eq!(desde_json(&format!(r#"{{"ntfy_servidor":{malo}}}"#)).ntfy_servidor, "https://ntfy.sh", "{malo}");
        }
    }
}
