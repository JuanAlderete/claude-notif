//! Entrada del plugin de opencode -> aviso. Es el segundo contrato del hook; el de Claude Code no cambia.
//!
//! El plugin le pasa al `hook` por stdin este JSON (una línea):
//! ```json
//! {
//!   "agente": "opencode",
//!   "evento": "terminado" | "error" | "permiso" | "pregunta",
//!   "sesion": "ses_abc",              // obligatorio
//!   "cwd": "C:\\repo",                // obligatorio
//!   "pid": 1234,                      // proceso de opencode: de ahí parte la búsqueda de su ventana
//!   "titulo": "título de la sesión",  // se muestra si no hay `resumen`; también identifica la ventana `OC | …`
//!   "resumen": "último texto del asistente",   // terminado / error
//!   "duracion_segundos": 42,                   // terminado / error
//!   "archivos": 3,                             // terminado
//!   "herramienta": "bash",                     // permiso: tipo de permiso de opencode
//!   "accion": "git push origin x",             // permiso: lo que se aprueba
//!   "pregunta": "¿Uso A o B?"                  // pregunta
//! }
//! ```
//! Por stdout el hook contesta un permiso con `{"decision":"allow"}` o `{"decision":"deny"}`; sin decisión, nada.
//! Un evento desconocido, sin `sesion` o sin `cwd`, o un JSON roto, se ignora.

use crate::aviso::{self, Agente, Aviso, Construido, Contexto, Estado, Resultado};
use crate::permiso;
use serde_json::Value;

/// Permisos de opencode cuyo texto de acción es todo el efecto (comando o ruta). Cualquier otro tipo (task,
/// webfetch, external_directory, herramientas MCP...) no se ve entero: la tarjeta se muestra sin Permitir.
const CON_PROMPT_VISIBLE: [&str; 7] = ["bash", "edit", "write", "read", "list", "glob", "grep"];

fn prompt_visible(herramienta: &str) -> bool {
    CON_PROMPT_VISIBLE.iter().any(|h| h.eq_ignore_ascii_case(herramienta))
}

pub fn es_opencode(entrada: &Value) -> bool {
    entrada.get("agente").and_then(Value::as_str) == Some("opencode")
}

/// Lo que un payload de opencode aporta para encontrar su ventana: el proceso del agente y el título de la sesión
/// (el que opencode muestra como `OC | <título>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Foco {
    pub pid: Option<u32>,
    pub titulo: Option<String>,
}

/// Para el foco: None si el payload no es de opencode; si lo es, su pid y su título cuando sirven.
/// Un payload de Claude Code se descarta con un `contains`, sin parsearlo.
pub fn foco_de(crudo: &str) -> Option<Foco> {
    if !crudo.contains("\"agente\"") {
        return None;
    }
    let entrada: Value = serde_json::from_str(crudo).ok()?;
    if !es_opencode(&entrada) {
        return None;
    }
    let pid = entrada.get("pid").and_then(Value::as_u64).and_then(|p| u32::try_from(p).ok()).filter(|p| *p != 0);
    let titulo = entrada.get("titulo").and_then(Value::as_str).filter(|t| !t.trim().is_empty()).map(str::to_string);
    Some(Foco { pid, titulo })
}

/// El título que opencode escribe en la ventana: `OC | ` + el título de la sesión, recortado a 40 unidades UTF-16
/// (hasta 37 + `…`). Espeja el TUI de opencode 2.4.3. El corte cae siempre entre caracteres enteros: partir un emoji
/// daría U+FFFD, que ninguna ventana muestra. Si opencode corta distinto, el «…» final hace que la ventana se busque
/// por el comienzo (`origen::elegir_mintty`).
pub fn titulo_en_ventana(titulo: &str) -> String {
    if titulo.encode_utf16().count() <= 40 {
        return format!("OC | {titulo}");
    }
    let mut unidades = 0;
    let recortado: String = titulo
        .chars()
        .take_while(|c| {
            unidades += c.len_utf16();
            unidades <= 37
        })
        .collect();
    format!("OC | {recortado}…")
}

pub fn construir(entrada: &Value, ctx: &Contexto) -> Option<Construido> {
    let texto = |k: &str| entrada.get(k).and_then(Value::as_str).unwrap_or("");
    let numero = |k: &str| entrada.get(k).and_then(Value::as_u64);
    let (sesion, cwd) = (texto("sesion"), texto("cwd"));
    if sesion.is_empty() || cwd.is_empty() {
        return None;
    }
    let duracion = numero("duracion_segundos");
    let resumen_o_titulo = (if texto("resumen").is_empty() { texto("titulo") } else { texto("resumen") }).to_string();
    let (mut resultado, mut archivos, mut pedido, mut suprimido, mut herramienta) = (None, None, None, false, "");
    let (estado, duracion_mostrada, cuerpo) = match entrada.get("evento")?.as_str()? {
        "terminado" => {
            archivos = numero("archivos").map(|n| u32::try_from(n).unwrap_or(u32::MAX));
            if aviso::termina_en_pregunta(texto("resumen")) {
                resultado = Some(Resultado::Pregunta);
                (Estado::Pregunta, None, resumen_o_titulo)
            } else {
                suprimido = duracion.is_some_and(|s| s < ctx.min_turno_segundos);
                resultado = Some(Resultado::Ok);
                (Estado::Termino, duracion, resumen_o_titulo)
            }
        }
        "error" => {
            resultado = Some(Resultado::Fallo);
            (Estado::Termino, duracion, resumen_o_titulo)
        }
        "permiso" => {
            herramienta = texto("herramienta");
            let accion = permiso::accion_de_texto(herramienta, texto("accion"));
            let completa = prompt_visible(herramienta) && !texto("accion").trim().is_empty() && permiso::texto_completo(texto("accion")) && accion.chars().count() <= aviso::MAX_RESUMEN;
            pedido = Some(permiso::pedido_para(herramienta, ctx.id_pedido, ctx.permiso_espera_segundos, completa));
            (Estado::Permiso, None, accion)
        }
        "pregunta" => (Estado::Pregunta, None, texto("pregunta").to_string()),
        _ => return None,
    };
    // La acción de un permiso es un comando o una ruta: no es markdown, no se limpia.
    let resumen = if pedido.is_some() { aviso::recortar(&cuerpo) } else { aviso::recortar(&aviso::limpiar_markdown(&cuerpo)) };
    let (proyecto, carpeta, worktree) = aviso::ubicar_con(cwd, ctx.leer_archivo);
    let aviso = Aviso {
        estado,
        iniciales: aviso::iniciales(&proyecto),
        proyecto,
        hora: format!("{:02}:{:02}", ctx.hora.0, ctx.hora.1),
        resumen,
        sesion: sesion.to_string(),
        cwd: cwd.to_string(),
        carpeta,
        worktree,
        abrir_chat: false,
        origen: ctx.origen.clone(),
        duracion_segundos: duracion_mostrada,
        resultado,
        archivos,
        pedido,
        desde_notificacion: false,
        herramienta: herramienta.to_string(),
        agente: Agente::Opencode,
    };
    Some(Construido { aviso, suprimido, inicio_ms: None })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aviso::{Agente, Contexto, Estado, Resultado, construir};
    use crate::origen::Origen;
    use crate::permiso::Pedido;
    use serde_json::{Value, json};

    fn sin_archivo(_: &str) -> Option<String> {
        None
    }

    fn ctx_con(min_turno_segundos: u64, permiso_espera_segundos: u64) -> Contexto<'static> {
        Contexto {
            entrypoint: None,
            hora: (11, 42),
            leer_archivo: &sin_archivo,
            origen: Origen::Ninguno,
            ahora_ms: 0,
            min_turno_segundos,
            permiso_espera_segundos,
            id_pedido: 7,
        }
    }

    fn base(extra: Value) -> Value {
        let mut v = json!({ "agente": "opencode", "sesion": "ses_abc", "cwd": "C:\\Repos\\ordenes" });
        for (k, val) in extra.as_object().unwrap() {
            v[k] = val.clone();
        }
        v
    }

    fn armar(extra: Value, min: u64) -> Option<crate::aviso::Construido> {
        construir(&base(extra), &ctx_con(min, 300))
    }

    fn aviso(extra: Value) -> crate::aviso::Aviso {
        armar(extra, 0).unwrap().aviso
    }

    fn permiso(herramienta: &str, accion: &str) -> crate::aviso::Aviso {
        aviso(json!({ "evento": "permiso", "herramienta": herramienta, "accion": accion }))
    }

    #[test]
    fn un_worktree_fuera_de_claude_se_ubica_en_el_repo_principal() {
        let leer = |r: &str| (r == "E:/tmp/diseno-sistema/.git").then(|| "gitdir: E:/Repos/ordenes/.git/worktrees/diseno-sistema
".to_string());
        let ctx = Contexto { leer_archivo: &leer, ..ctx_con(0, 300) };
        let entrada = base(json!({ "evento": "terminado", "cwd": r"E:\tmp\diseno-sistema", "resumen": "ok" }));
        let a = construir(&entrada, &ctx).unwrap().aviso;
        assert_eq!((a.proyecto.as_str(), a.carpeta.as_str(), a.worktree.as_str()), ("ordenes", "E:/Repos/ordenes", "diseno-sistema"));
        // Un cwd normal sin `.git` legible queda como estaba.
        let b = aviso(json!({ "evento": "terminado", "resumen": "ok" }));
        assert_eq!((b.proyecto.as_str(), b.worktree.as_str()), ("ordenes", ""));
    }

    // --- terminado ---

    #[test]
    fn terminado_arma_un_termino_con_lo_que_trae_el_plugin() {
        let a = aviso(json!({ "evento": "terminado", "resumen": "Listo y probado.", "duracion_segundos": 42, "archivos": 3 }));
        assert_eq!((a.estado.clone(), a.agente, a.resultado), (Estado::Termino, Agente::Opencode, Some(Resultado::Ok)));
        assert_eq!((a.proyecto.as_str(), a.iniciales.as_str(), a.sesion.as_str(), a.cwd.as_str()), ("ordenes", "OR", "ses_abc", "C:\\Repos\\ordenes"));
        assert_eq!((a.resumen.as_str(), a.duracion_segundos, a.archivos, a.hora.as_str()), ("Listo y probado.", Some(42), Some(3), "11:42"));
        assert_eq!((a.abrir_chat, a.pedido, a.desde_notificacion, a.herramienta.as_str()), (false, None, false, ""));
        assert_eq!(a.texto_estado(), "Terminó en 42s · 3 archivos · opencode");
        // Otro caso: barras normales, sin duración ni archivos.
        let b = aviso(json!({ "evento": "terminado", "cwd": "D:/trabajo/agenda", "sesion": "ses_2", "resumen": "Hecho." }));
        assert_eq!((b.proyecto.as_str(), b.duracion_segundos, b.archivos, b.sesion.as_str()), ("agenda", None, None, "ses_2"));
    }

    #[test]
    fn el_resumen_se_limpia_de_markdown_y_se_recorta() {
        let a = aviso(json!({ "evento": "terminado", "resumen": "## Listo\n- **hecho** en `main.rs`" }));
        assert_eq!(a.resumen, "Listo hecho en main.rs");
        let enorme = "ñ".repeat(10_000);
        let b = aviso(json!({ "evento": "terminado", "resumen": enorme }));
        assert_eq!(b.resumen.chars().count(), 330);
        assert!(b.resumen.ends_with('…'));
    }

    #[test]
    fn un_terminado_que_termina_en_pregunta_es_una_pregunta() {
        let a = aviso(json!({ "evento": "terminado", "resumen": "¿Lo hago con A o con B?", "duracion_segundos": 1, "archivos": 2 }));
        assert_eq!((a.estado, a.resultado, a.archivos, a.duracion_segundos), (Estado::Pregunta, Some(Resultado::Pregunta), Some(2), None));
        // Ni siquiera un turno corto con pregunta se suprime.
        assert!(!armar(json!({ "evento": "terminado", "resumen": "¿Seguimos?", "duracion_segundos": 1 }), 30).unwrap().suprimido);
    }

    #[test]
    fn un_turno_corto_se_suprime_pero_se_devuelve_para_registrarlo() {
        let corto = |s: u64| armar(json!({ "evento": "terminado", "resumen": "ok", "duracion_segundos": s }), 30).unwrap();
        assert!(corto(5).suprimido);
        assert!(corto(29).suprimido);
        assert!(!corto(30).suprimido, "justo el umbral avisa");
        assert!(!corto(31).suprimido);
        assert!(!armar(json!({ "evento": "terminado", "resumen": "ok" }), 30).unwrap().suprimido, "sin duración nunca se suprime");
        assert!(!armar(json!({ "evento": "terminado", "resumen": "ok", "duracion_segundos": 0 }), 0).unwrap().suprimido, "umbral 0 avisa siempre");
    }

    #[test]
    fn un_error_es_un_fallo_y_el_umbral_no_lo_suprime() {
        let c = armar(json!({ "evento": "error", "resumen": "Se cayó la API", "duracion_segundos": 1 }), 30).unwrap();
        assert!(!c.suprimido);
        assert_eq!((c.aviso.estado, c.aviso.resultado, c.aviso.duracion_segundos, c.aviso.resumen.as_str()), (Estado::Termino, Some(Resultado::Fallo), Some(1), "Se cayó la API"));
        assert_eq!(c.aviso.agente, Agente::Opencode);
    }

    #[test]
    fn sin_resumen_muestra_el_titulo_y_sin_ninguno_queda_vacio() {
        assert_eq!(aviso(json!({ "evento": "terminado", "titulo": "Arreglar el login" })).resumen, "Arreglar el login");
        assert_eq!(aviso(json!({ "evento": "error", "resumen": "", "titulo": "Arreglar el login" })).resumen, "Arreglar el login");
        assert_eq!(aviso(json!({ "evento": "terminado" })).resumen, "");
        assert_eq!(aviso(json!({ "evento": "terminado", "resumen": "Hecho.", "titulo": "otro" })).resumen, "Hecho.");
    }

    // --- permiso ---

    #[test]
    fn el_permiso_lleva_pedido_con_botones_y_la_accion_tal_cual() {
        let a = permiso("bash", "git push origin x");
        assert_eq!((a.estado.clone(), a.agente, a.herramienta.as_str(), a.resumen.as_str()), (Estado::Permiso, Agente::Opencode, "bash", "git push origin x"));
        assert_eq!(a.pedido, Some(Pedido { id: 7, botones: true, completa: true, espera_segundos: 300 }));
        let b = permiso("edit", "src/lib/main.rs");
        assert_eq!((b.herramienta.as_str(), b.resumen.as_str(), b.pedido.map(|p| p.completa)), ("edit", "src/lib/main.rs", Some(true)));
        // Una acción con espacios y tabs sigue siendo una línea.
        assert_eq!(permiso("bash", "ls   -la\t/tmp").pedido.map(|p| p.completa), Some(true));
    }

    #[test]
    fn la_accion_de_un_permiso_no_se_trata_como_markdown() {
        assert_eq!(permiso("bash", "echo **a** `b` > out_file").resumen, "echo **a** `b` > out_file");
    }

    #[test]
    fn una_accion_en_varias_lineas_no_ofrece_permitir() {
        for accion in ["ls\nrm -rf /", "ls\r\nrm", "a\u{2028}b", "a\u{2029}b", "a\u{85}b", "a\u{b}b", "a\u{c}b"] {
            let a = permiso("bash", accion);
            assert_eq!(a.pedido.map(|p| (p.botones, p.completa)), Some((true, false)), "{accion:?}");
            assert!(!a.resumen.contains(['\n', '\r', '\u{2028}']), "{accion:?}");
        }
    }

    #[test]
    fn una_accion_demasiado_larga_no_ofrece_permitir() {
        let justo = "a".repeat(330);
        assert_eq!(permiso("bash", &justo).pedido.map(|p| p.completa), Some(true));
        let largo = "a".repeat(331);
        let a = permiso("bash", &largo);
        assert_eq!(a.pedido.map(|p| p.completa), Some(false));
        assert_eq!(a.resumen.chars().count(), 330);
        let enorme = "ñ".repeat(5_000);
        assert_eq!(permiso("bash", &enorme).pedido.map(|p| p.completa), Some(false));
    }

    #[test]
    fn task_y_webfetch_nunca_se_ven_enteros_pero_se_pueden_rechazar() {
        for h in ["task", "webfetch"] {
            let a = permiso(h, "algo corto");
            assert_eq!(a.pedido.map(|p| (p.botones, p.completa)), Some((true, false)), "{h}");
        }
    }

    #[test]
    fn un_permiso_sin_accion_visible_no_ofrece_permitir() {
        let completa = |extra: Value| aviso(extra).pedido.map(|p| (p.botones, p.completa));
        for accion in [json!(""), json!("   "), json!("\t"), json!(7), json!(null), json!(["ls"])] {
            let r = completa(json!({ "evento": "permiso", "herramienta": "bash", "accion": accion.clone() }));
            assert_eq!(r, Some((true, false)), "{accion}");
        }
        assert_eq!(completa(json!({ "evento": "permiso", "herramienta": "bash" })), Some((true, false)), "sin accion");
    }

    #[test]
    fn solo_los_permisos_conocidos_se_ven_enteros() {
        for h in ["bash", "edit", "write", "read", "list", "glob", "grep", "Bash", "EDIT", "Grep"] {
            assert_eq!(permiso(h, "algo").pedido.map(|p| p.completa), Some(true), "{h}");
        }
        for h in ["task", "webfetch", "Task", "WebFetch", "external_directory", "doom_loop", "mcp_x_tool", ""] {
            assert_eq!(permiso(h, "algo").pedido.map(|p| p.completa), Some(false), "{h:?}");
        }
    }

    #[test]
    fn un_permiso_sin_herramienta_o_con_la_espera_en_cero_no_lleva_botones() {
        let a = aviso(json!({ "evento": "permiso", "accion": "ls" }));
        assert_eq!((a.estado, a.herramienta.as_str(), a.pedido.map(|p| p.botones)), (Estado::Permiso, "", Some(false)));
        let b = construir(&base(json!({ "evento": "permiso", "herramienta": "bash", "accion": "ls" })), &ctx_con(0, 0)).unwrap().aviso;
        assert_eq!(b.pedido.map(|p| p.botones), Some(false));
        let c = construir(&base(json!({ "evento": "permiso", "herramienta": "bash", "accion": "ls" })), &ctx_con(0, 5_000)).unwrap().aviso;
        assert_eq!(c.pedido.map(|p| p.espera_segundos), Some(340));
    }

    #[test]
    fn un_permiso_sin_accion_muestra_la_herramienta() {
        assert_eq!(aviso(json!({ "evento": "permiso", "herramienta": "bash" })).resumen, "bash");
        assert_eq!(aviso(json!({ "evento": "permiso", "herramienta": "bash", "accion": "   " })).resumen, "bash");
        assert_eq!(aviso(json!({ "evento": "permiso" })).resumen, "una herramienta");
    }

    // --- pregunta ---

    #[test]
    fn la_pregunta_no_lleva_botones() {
        let a = aviso(json!({ "evento": "pregunta", "pregunta": "¿Uso A o B?" }));
        assert_eq!((a.estado.clone(), a.resumen.as_str(), a.pedido, a.agente), (Estado::Pregunta, "¿Uso A o B?", None, Agente::Opencode));
        let b = aviso(json!({ "evento": "pregunta", "pregunta": "Qué rama?" }));
        assert_eq!(b.resumen, "Qué rama?");
        assert_eq!(aviso(json!({ "evento": "pregunta" })).resumen, "");
    }

    // --- lo que se ignora ---

    #[test]
    fn lo_que_no_cumple_el_contrato_se_ignora() {
        let casos = [
            json!({ "evento": "desconocido" }),
            json!({ "evento": 5 }),
            json!({ "evento": null }),
            json!({ "evento": "TERMINADO" }),
            json!({ "evento": "terminado", "sesion": "" }),
            json!({ "evento": "terminado", "sesion": 12 }),
            json!({ "evento": "terminado", "sesion": null }),
            json!({ "evento": "terminado", "cwd": "" }),
            json!({ "evento": "terminado", "cwd": 3 }),
        ];
        for caso in casos {
            assert!(armar(caso.clone(), 0).is_none(), "{caso}");
        }
        for sin in ["evento", "sesion", "cwd"] {
            let mut v = base(json!({ "evento": "terminado" }));
            v.as_object_mut().unwrap().remove(sin);
            assert!(construir(&v, &ctx_con(0, 300)).is_none(), "sin {sin}");
        }
        for v in [Value::Null, json!("opencode"), json!([1]), json!(7)] {
            assert!(construir(&v, &ctx_con(0, 300)).is_none(), "{v}");
        }
    }

    #[test]
    fn los_campos_numericos_con_tipo_equivocado_se_tratan_como_ausentes() {
        for dur in [json!("42"), json!(-1), json!(1.5), json!(null), json!([1])] {
            let c = armar(json!({ "evento": "terminado", "resumen": "ok", "duracion_segundos": dur.clone(), "archivos": dur.clone() }), 30).unwrap();
            assert_eq!((c.aviso.duracion_segundos, c.aviso.archivos, c.suprimido), (None, None, false), "{dur}");
        }
        let a = aviso(json!({ "evento": "terminado", "archivos": 5_000_000_000u64 }));
        assert_eq!(a.archivos, Some(u32::MAX));
        for r in [json!(7), json!(null), json!({ "x": 1 })] {
            assert_eq!(aviso(json!({ "evento": "terminado", "resumen": r.clone(), "titulo": r })).resumen, "");
        }
    }

    // --- despacho y foco ---

    #[test]
    fn solo_agente_opencode_entra_por_este_camino() {
        assert!(es_opencode(&json!({ "agente": "opencode" })));
        for v in [json!({ "agente": "claude" }), json!({ "agente": 1 }), json!({ "agente": null }), json!({}), json!(null), json!("opencode")] {
            assert!(!es_opencode(&v), "{v}");
        }
        // Un payload de Claude Code sigue su camino aunque diga "opencode" en otro campo.
        let stop = json!({ "hook_event_name": "Stop", "session_id": "s", "cwd": "C:/r/x", "last_assistant_message": "opencode" });
        let a = construir(&stop, &ctx_con(0, 300)).unwrap().aviso;
        assert_eq!(a.agente, Agente::ClaudeCode);
    }

    #[test]
    fn el_titulo_de_opencode_es_el_de_la_ventana() {
        assert_eq!(titulo_en_ventana("Arreglar el login"), "OC | Arreglar el login");
        assert_eq!(titulo_en_ventana(&"x".repeat(40)), format!("OC | {}", "x".repeat(40)));
        assert_eq!(titulo_en_ventana(&"x".repeat(41)), format!("OC | {}…", "x".repeat(37)));
        assert_eq!(titulo_en_ventana("Notificaciones Claude/opencode con Git Bash"), "OC | Notificaciones Claude/opencode con Gi…");
    }

    #[test]
    fn el_recorte_no_parte_un_emoji() {
        // #13 (revisión): un emoji en las unidades 36-37 quedaba partido y salía U+FFFD, que ninguna ventana muestra.
        let titulo = format!("{}😀{}", "x".repeat(36), "y".repeat(5));
        let r = titulo_en_ventana(&titulo);
        assert!(!r.contains('\u{FFFD}'), "{r}");
        assert_eq!(r, format!("OC | {}…", "x".repeat(36)));
    }

    #[test]
    fn el_foco_toma_pid_y_titulo_solo_de_un_payload_de_opencode() {
        let crudo = |v: Value| v.to_string();
        let foco = |pid, titulo: Option<&str>| Some(Foco { pid, titulo: titulo.map(str::to_string) });
        assert_eq!(foco_de(&crudo(base(json!({ "evento": "terminado", "pid": 1234, "titulo": "Mi sesión" })))), foco(Some(1234), Some("Mi sesión")));
        assert_eq!(foco_de(&crudo(base(json!({ "evento": "terminado" })))), foco(None, None), "opencode sin pid ni título");
        assert_eq!(foco_de(&crudo(base(json!({ "evento": "permiso", "titulo": "Otra" })))), foco(None, Some("Otra")));
        for malo in [json!("1234"), json!(-5), json!(0), json!(1.5), json!(4_294_967_296u64), json!(null)] {
            assert_eq!(foco_de(&crudo(base(json!({ "pid": malo.clone() })))), foco(None, None), "{malo}");
        }
        for malo in [json!(""), json!("   "), json!(5), json!(null)] {
            assert_eq!(foco_de(&crudo(base(json!({ "titulo": malo.clone() })))), foco(None, None), "{malo}");
        }
        assert_eq!(foco_de(r#"{"hook_event_name":"Stop","cwd":"C:/r","pid":99}"#), None);
        assert_eq!(foco_de(r#"{"agente":"claude","pid":99}"#), None);
        assert_eq!(foco_de(r#"{"nota":"opencode","pid":99}"#), None);
        // Un payload de Claude Code que solo menciona opencode (cwd, texto) no llega al segundo parseo.
        assert_eq!(foco_de(r#"{"hook_event_name":"Stop","cwd":"C:/r/opencode","pid":99}"#), None);
        assert_eq!(foco_de(r#"{"agente":"opencode","pid":99}"#), foco(Some(99), None));
        for roto in ["", "{no", "null", "[\"opencode\"]", "opencode"] {
            assert_eq!(foco_de(roto), None, "{roto:?}");
        }
    }
}
