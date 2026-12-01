//! Registro diario: `%LOCALAPPDATA%\claude-notif\registro.jsonl`, una línea JSON por evento del hook.
//! Solo lleva metadatos (hora, sesión, proyecto, tipo, duración, resultado): nunca resúmenes, comandos, rutas ni entradas de herramientas.

use crate::aviso::{Agente, Construido, Estado, Resultado};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;

pub const DIA_MS: i64 = 86_400_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evento {
    /// Cuándo pasó, en milisegundos desde 1970 (UTC).
    pub ts: i64,
    pub sesion: String,
    pub proyecto: String,
    pub evento: Estado,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duracion_s: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resultado: Option<Resultado>,
    /// Cuándo empezó el turno de este Stop (el último pedido real de la persona): de acá sale el tiempo de respuesta.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inicio: Option<i64>,
    /// true: un turno corto que no avisó (igual es un turno).
    #[serde(default, skip_serializing_if = "es_falso")]
    pub suprimido: bool,
    /// Quién avisó: "claude-code" u "opencode". Las líneas viejas no lo tienen y son de Claude Code.
    #[serde(default)]
    pub agente: Agente,
}

fn es_falso(b: &bool) -> bool {
    !*b
}

pub fn evento_de(c: &Construido, ts: i64) -> Evento {
    Evento {
        ts,
        sesion: c.aviso.sesion.clone(),
        proyecto: c.aviso.proyecto.clone(),
        evento: c.aviso.estado.clone(),
        duracion_s: c.aviso.duracion_segundos,
        resultado: c.aviso.resultado,
        inicio: c.inicio_ms,
        suprimido: c.suprimido,
        agente: c.aviso.agente,
    }
}

/// La línea JSON, sin salto de línea.
pub fn linea(e: &Evento) -> String {
    serde_json::to_string(e).unwrap_or_default()
}

/// Los eventos que se pueden leer; las líneas rotas o vacías se saltean.
pub fn leer(contenido: &str) -> Vec<Evento> {
    contenido.trim_start_matches('\u{feff}').lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// El contenido sin las líneas rotas ni las anteriores a `limite_ms`.
pub fn purgar(contenido: &str, limite_ms: i64) -> String {
    leer(contenido).iter().filter(|e| e.ts >= limite_ms).map(|e| linea(e) + "\n").collect()
}

/// Cuándo empieza lo que se conserva: `dias` días antes de ahora.
fn limite_ms(ahora_ms: i64, dias: u64) -> i64 {
    ahora_ms.saturating_sub(i64::try_from(dias).unwrap_or(i64::MAX).saturating_mul(DIA_MS))
}

/// Purgar es reescribir el archivo entero: solo cuando la primera línea (la más vieja) pasó el límite por más de un día,
/// así pasa a lo sumo una vez por día. Una primera línea rota también dispara la purga.
pub fn hay_que_purgar(primera_linea: Option<&str>, ahora_ms: i64, dias: u64) -> bool {
    let Some(primera) = primera_linea.map(|l| l.trim_start_matches('\u{feff}')).filter(|l| !l.trim().is_empty()) else { return false };
    serde_json::from_str::<Evento>(primera).map_or(true, |e| e.ts < limite_ms(ahora_ms, dias).saturating_sub(DIA_MS))
}

/// Agrega el evento y, si hace falta, purga lo viejo. `dias == 0` desactiva el registro.
pub fn anexar(ruta: &Path, e: &Evento, ahora_ms: i64, dias: u64) -> std::io::Result<()> {
    if dias == 0 {
        return Ok(());
    }
    if let Some(dir) = ruta.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut archivo = std::fs::OpenOptions::new().create(true).append(true).open(ruta)?;
    // Una sola escritura: las líneas de hooks concurrentes no se mezclan.
    archivo.write_all((linea(e) + "\n").as_bytes())?;
    drop(archivo);
    purgar_si_hace_falta(ruta, ahora_ms, dias)
}

fn purgar_si_hace_falta(ruta: &Path, ahora_ms: i64, dias: u64) -> std::io::Result<()> {
    let mut primera = String::new();
    BufReader::new(std::fs::File::open(ruta)?).read_line(&mut primera)?;
    if !hay_que_purgar(Some(&primera), ahora_ms, dias) {
        return Ok(());
    }
    let nuevo = purgar(&String::from_utf8_lossy(&std::fs::read(ruta)?), limite_ms(ahora_ms, dias));
    let temporal = ruta.with_extension("jsonl.tmp");
    std::fs::write(&temporal, nuevo)?;
    std::fs::rename(&temporal, ruta)
}

// Modos de falla:
// - Archivo vacío, sin saltos de línea, con líneas rotas, BOM o en blanco: se saltean, nunca se corta.
// - Privacidad: la línea tiene solo los campos del esquema; ni el resumen del aviso ni el comando ni la cwd llegan.
// - Purga: borde exacto del límite (queda), un milisegundo antes (se va); línea rota se descarta al reescribir.
// - Escritura: carpeta ausente se crea; ruta imposible -> Err (el hook lo manda a errores.log y sigue).
// - dias 0: no escribe nada. Sin evento con inicio: la línea no lleva el campo.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::aviso::{Agente, Contexto, construir};
    use crate::origen::Origen;
    use serde_json::{Value, json};

    const AHORA: i64 = 1_800_000_000_000;

    fn evento(ts: i64) -> Evento {
        Evento { ts, sesion: "s1".into(), proyecto: "ordenes".into(), evento: Estado::Termino, duracion_s: None, resultado: None, inicio: None, suprimido: false, agente: Agente::ClaudeCode }
    }

    fn carpeta(nombre: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("claude-notif-test-registro-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn sin_archivo(_: &str) -> Option<String> {
        None
    }

    fn construido(entrada: Value) -> Construido {
        let ctx = Contexto { entrypoint: None, hora: (1, 2), leer_archivo: &sin_archivo, origen: Origen::Vscode, ahora_ms: 0, min_turno_segundos: 0, permiso_espera_segundos: 300, id_pedido: 1 };
        construir(&entrada, &ctx).unwrap()
    }

    #[test]
    fn la_linea_lleva_solo_los_campos_del_esquema() {
        let e = Evento { duracion_s: Some(252), resultado: Some(Resultado::Fallo), inicio: Some(AHORA - 5), suprimido: true, ..evento(AHORA) };
        let v: Value = serde_json::from_str(&linea(&e)).unwrap();
        let mut claves: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        claves.sort_unstable();
        assert_eq!(claves, ["agente", "duracion_s", "evento", "inicio", "proyecto", "resultado", "sesion", "suprimido", "ts"]);
        assert_eq!((v["evento"].as_str(), v["resultado"].as_str(), v["duracion_s"].as_u64()), (Some("termino"), Some("fallo"), Some(252)));
        // Sin datos opcionales la línea es mínima.
        let v: Value = serde_json::from_str(&linea(&evento(AHORA))).unwrap();
        assert_eq!(v.as_object().unwrap().len(), 5);
        assert_eq!(v["agente"].as_str(), Some("claude-code"));
    }

    #[test]
    fn la_linea_nunca_filtra_el_resumen_el_comando_ni_la_ruta() {
        let stop = construido(json!({"hook_event_name":"Stop","session_id":"s1","cwd":"C:/Repos/ordenes","last_assistant_message":"SECRETO-resumen"}));
        let permiso = construido(json!({"hook_event_name":"PermissionRequest","session_id":"s1","cwd":"C:/Repos/ordenes","tool_name":"Bash","tool_input":{"command":"rm -rf SECRETO-comando"}}));
        for c in [stop, permiso] {
            let l = linea(&evento_de(&c, AHORA));
            for prohibido in ["SECRETO", "Repos", "rm -rf", "Bash"] {
                assert!(!l.contains(prohibido), "{prohibido} en {l}");
            }
            assert!(l.contains("ordenes"));
        }
    }

    #[test]
    fn evento_de_copia_los_datos_del_aviso() {
        let permiso = construido(json!({"hook_event_name":"PermissionRequest","session_id":"s9","cwd":"C:/Repos/tienda","tool_name":"Bash","tool_input":{"command":"ls"}}));
        let e = evento_de(&permiso, AHORA);
        assert_eq!((e.ts, e.sesion.as_str(), e.proyecto.as_str(), e.evento.clone(), e.suprimido), (AHORA, "s9", "tienda", Estado::Permiso, false));
        let otro = construido(json!({"hook_event_name":"Notification","notification_type":"elicitation_dialog","session_id":"s2","cwd":"C:/x/api","message":"?"}));
        let e = evento_de(&otro, AHORA + 1);
        assert_eq!((e.ts, e.sesion.as_str(), e.proyecto.as_str(), e.evento.clone()), (AHORA + 1, "s2", "api", Estado::Pregunta));
    }

    #[test]
    fn el_agente_de_opencode_queda_en_la_linea_y_una_linea_vieja_es_de_claude_code() {
        let oc = construido(json!({"agente":"opencode","evento":"terminado","sesion":"ses_1","cwd":"C:/Repos/ordenes","resumen":"SECRETO-resumen"}));
        let l = linea(&evento_de(&oc, AHORA));
        assert!(!l.contains("SECRETO"));
        let v: Value = serde_json::from_str(&l).unwrap();
        assert_eq!((v["agente"].as_str(), v["sesion"].as_str(), v["evento"].as_str()), (Some("opencode"), Some("ses_1"), Some("termino")));
        let vieja = r#"{"ts":5,"sesion":"s","proyecto":"p","evento":"termino"}"#;
        assert_eq!(leer(vieja)[0].agente, Agente::ClaudeCode);
        assert_eq!(evento_de(&construido(json!({"hook_event_name":"Stop","session_id":"s","cwd":"C:/x/api","last_assistant_message":"ok"})), AHORA).agente, Agente::ClaudeCode);
    }

    #[test]
    fn leer_saltea_lo_roto_lo_vacio_y_el_bom() {
        let a = linea(&evento(1));
        let b = linea(&evento(2));
        let crudo = format!("\u{feff}{a}\n\n{{roto\nnull\n{{\"ts\":5}}\n   \n{b}");
        let ts: Vec<i64> = leer(&crudo).iter().map(|e| e.ts).collect();
        assert_eq!(ts, [1, 2]);
        assert!(leer("").is_empty());
        assert!(leer("\n\n").is_empty());
    }

    #[test]
    fn purgar_respeta_el_borde_y_descarta_lo_roto() {
        let limite = AHORA - 90 * DIA_MS;
        let crudo = [linea(&evento(limite - 1)), "{roto".into(), linea(&evento(limite)), linea(&evento(limite + 1))].join("\n");
        let ts: Vec<i64> = leer(&purgar(&crudo, limite)).iter().map(|e| e.ts).collect();
        assert_eq!(ts, [limite, limite + 1]);
        let salida = purgar(&crudo, limite);
        assert!(salida.ends_with('\n') && !salida.contains("roto"));
        assert_eq!(purgar("", limite), "");
        assert_eq!(purgar(&linea(&evento(limite - 1)), limite), "");
    }

    #[test]
    fn hay_que_purgar_una_vez_por_dia() {
        let limite = AHORA - 90 * DIA_MS;
        assert!(!hay_que_purgar(None, AHORA, 90));
        assert!(!hay_que_purgar(Some(&linea(&evento(AHORA))), AHORA, 90));
        assert!(!hay_que_purgar(Some(&linea(&evento(limite))), AHORA, 90));
        assert!(!hay_que_purgar(Some(&linea(&evento(limite - DIA_MS))), AHORA, 90), "justo un día de gracia");
        assert!(hay_que_purgar(Some(&linea(&evento(limite - DIA_MS - 1))), AHORA, 90));
        assert!(hay_que_purgar(Some("{roto"), AHORA, 90));
        assert!(!hay_que_purgar(Some("   "), AHORA, 90), "una línea en blanco no es motivo");
    }

    #[test]
    fn anexar_crea_la_carpeta_y_agrega_una_linea_por_evento() {
        let dir = carpeta("anexa");
        let ruta = dir.join("sub").join("registro.jsonl");
        anexar(&ruta, &evento(AHORA), AHORA, 90).unwrap();
        anexar(&ruta, &Evento { sesion: "s2".into(), ..evento(AHORA + 1) }, AHORA + 1, 90).unwrap();
        let eventos = leer(&std::fs::read_to_string(&ruta).unwrap());
        assert_eq!(eventos.iter().map(|e| (e.ts, e.sesion.as_str())).collect::<Vec<_>>(), [(AHORA, "s1"), (AHORA + 1, "s2")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn anexar_purga_lo_viejo_cuando_la_primera_linea_se_pasa() {
        let dir = carpeta("purga");
        std::fs::create_dir_all(&dir).unwrap();
        let ruta = dir.join("registro.jsonl");
        let viejo = AHORA - 100 * DIA_MS;
        let reciente = AHORA - 10 * DIA_MS;
        std::fs::write(&ruta, format!("{}\n{{roto\n{}\n", linea(&evento(viejo)), linea(&evento(reciente)))).unwrap();
        anexar(&ruta, &evento(AHORA), AHORA, 90).unwrap();
        let ts: Vec<i64> = leer(&std::fs::read_to_string(&ruta).unwrap()).iter().map(|e| e.ts).collect();
        assert_eq!(ts, [reciente, AHORA]);
        assert!(!dir.join("registro.jsonl.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn anexar_con_cero_dias_no_escribe_y_una_linea_rota_inicial_dispara_la_purga() {
        let dir = carpeta("cero");
        let ruta = dir.join("registro.jsonl");
        anexar(&ruta, &evento(AHORA), AHORA, 0).unwrap();
        assert!(!ruta.exists());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&ruta, "{roto\n").unwrap();
        anexar(&ruta, &evento(AHORA), AHORA, 90).unwrap();
        assert_eq!(leer(&std::fs::read_to_string(&ruta).unwrap()).len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn anexar_en_una_ruta_imposible_falla_sin_entrar_en_panico() {
        let dir = carpeta("imposible");
        std::fs::create_dir_all(dir.join("registro.jsonl")).unwrap(); // una carpeta donde va el archivo
        assert!(anexar(&dir.join("registro.jsonl"), &evento(AHORA), AHORA, 90).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
