//! Pedidos de permiso desde la tarjeta: la decisión, el pedido que viaja con el aviso y el texto de la acción.

use crate::aviso::Aviso;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

/// Lo que se le contesta a Claude Code. `SinDecision` deja que aparezca el diálogo normal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Permitir,
    Rechazar,
    SinDecision,
}

/// Cuánto espera el hook como máximo: el hook de settings.json tiene timeout 360 y hay que salir antes.
pub const ESPERA_MAXIMA_SEGUNDOS: u64 = 340;

/// El pedido de un PermissionRequest, tal como viaja en el aviso hasta el popup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pedido {
    pub id: u64,
    /// false: la tarjeta no tiene botones y el hook no espera (preguntas y planes).
    pub botones: bool,
    /// true: la acción entera cabe en lo que muestra la tarjeta. Si no, Permitir no se ofrece (rechazar siempre se puede).
    #[serde(default)]
    pub completa: bool,
    pub espera_segundos: u64,
}

/// Mensaje del hook que lanzó el popup para engancharse a un pedido que ya está en la tarjeta.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Espera {
    pub esperar: u64,
}

/// Lo que el popup puede recibir por el pipe.
#[derive(Debug, PartialEq, Eq)]
pub enum Mensaje {
    Aviso(Box<Aviso>),
    Espera(u64),
}

/// Margen del popup sobre la espera del hook: el hook se rinde primero y el popup limpia después.
const MARGEN_PLAZO_MS: u64 = 2_000;

impl Pedido {
    /// Cuánto lo conserva el popup antes de darlo por vencido.
    pub fn plazo_ms(&self) -> u64 {
        self.espera_segundos.saturating_mul(1000).saturating_add(MARGEN_PLAZO_MS)
    }
}

pub fn leer_mensaje(datos: &[u8]) -> Option<Mensaje> {
    if let Ok(aviso) = serde_json::from_slice::<Aviso>(datos) {
        return Some(Mensaje::Aviso(Box::new(aviso)));
    }
    serde_json::from_slice::<Espera>(datos).ok().map(|e| Mensaje::Espera(e.esperar))
}

impl Decision {
    pub fn a_byte(self) -> u8 {
        match self {
            Decision::SinDecision => 0,
            Decision::Permitir => 1,
            Decision::Rechazar => 2,
        }
    }

    /// Cualquier byte que no sea un permiso o un rechazo explícito no decide nada.
    pub fn desde_byte(b: u8) -> Decision {
        match b {
            1 => Decision::Permitir,
            2 => Decision::Rechazar,
            _ => Decision::SinDecision,
        }
    }

    /// Lo que se imprime por stdout; None = no imprimir nada.
    pub fn salida_hook(self) -> Option<String> {
        let decision = match self {
            Decision::Permitir => serde_json::json!({ "behavior": "allow" }),
            Decision::Rechazar => serde_json::json!({ "behavior": "deny", "message": "Rechazado desde la notificación" }),
            Decision::SinDecision => return None,
        };
        serde_json::to_string(&serde_json::json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": decision } })).ok()
    }
}

/// ¿Un texto de acción se puede mostrar entero? No si tiene saltos de línea de cualquier tipo (al colapsarlos se
/// esconde la estructura), ni con caracteres de control, invisibles o de dirección (lo que se ve no sería lo que
/// corre), ni si es más largo de lo que se conserva.
pub fn texto_completo(texto: &str) -> bool {
    let oculto = |c: char| {
        (c.is_whitespace() && c != ' ' && c != '\t')
            || (c.is_control() && c != '\t')
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206f}' | '\u{feff}')
    };
    !texto.contains(oculto) && texto.chars().count() <= MAX_ACCION
}

/// La acción de un permiso que ya viene como texto (opencode), en una línea; sin texto, el nombre de la herramienta.
pub fn accion_de_texto(herramienta: &str, texto: &str) -> String {
    let linea = en_una_linea(texto);
    match (linea.is_empty(), herramienta.is_empty()) {
        (false, _) => linea,
        (true, false) => herramienta.to_string(),
        (true, true) => "una herramienta".to_string(),
    }
}

impl Decision {
    /// Lo que se le imprime al plugin de opencode: una línea con `allow` o `deny`; None = no imprimir nada.
    pub fn salida_opencode(self) -> Option<String> {
        let decision = match self {
            Decision::Permitir => "allow",
            Decision::Rechazar => "deny",
            Decision::SinDecision => return None,
        };
        serde_json::to_string(&serde_json::json!({ "decision": decision })).ok()
    }
}

/// Herramientas cuyo permiso no se puede contestar desde afuera (necesitan que la persona elija o apruebe el plan).
pub(crate) const SIN_BOTONES: [&str; 2] = ["AskUserQuestion", "ExitPlanMode"];
const MAX_ACCION: usize = 2000;

pub fn pedido_para(herramienta: &str, id: u64, espera_segundos: u64, completa: bool) -> Pedido {
    let botones = !herramienta.is_empty() && !SIN_BOTONES.contains(&herramienta) && espera_segundos > 0;
    Pedido { id, botones, completa, espera_segundos: espera_segundos.min(ESPERA_MAXIMA_SEGUNDOS) }
}

/// Herramientas cuyo resumen (descripción o URL) deja afuera el prompt que de verdad manda: nunca se ven enteras.
/// Edit/Write sí: aprobar por la ruta es la misma decisión que "aceptar ediciones" en Claude Code.
const CON_PROMPT_OCULTO: [&str; 3] = ["Task", "Agent", "WebFetch"];

/// ¿La tarjeta puede mostrar la acción entera? No si tiene saltos de línea de cualquier tipo (al colapsarlos se
/// esconde la estructura), si es más larga de lo que se conserva, o si el resumen deja afuera lo que se ejecuta.
pub fn accion_completa(herramienta: &str, entrada: Option<&Value>) -> bool {
    if CON_PROMPT_OCULTO.contains(&herramienta) {
        return false;
    }
    let crudo = texto_crudo(herramienta, entrada).or_else(|| entrada_compacta(herramienta, entrada)).unwrap_or_default();
    texto_completo(&crudo)
}

/// Permitir solo se ofrece si lo que se aprueba se ve entero: la acción completa y sin recortar por las líneas de la tarjeta.
pub fn permitir_visible(accion_completa: bool, lineas: u32, max_lineas: u32) -> bool {
    accion_completa && lineas <= max_lineas
}

fn en_una_linea(texto: &str) -> String {
    texto.chars().take(MAX_ACCION).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cadena<'a>(entrada: Option<&'a Value>, clave: &str) -> Option<&'a str> {
    entrada?.get(clave)?.as_str().filter(|t| !t.trim().is_empty())
}

/// Lo que dice la entrada de la herramienta, tal cual viene (sin colapsar espacios ni cortar). None: no hay un campo
/// que la describa mejor que su JSON.
fn texto_crudo(herramienta: &str, entrada: Option<&Value>) -> Option<String> {
    let un_campo = |clave| cadena(entrada, clave).map(str::to_string);
    match herramienta {
        "Bash" => un_campo("command"),
        "Edit" | "Write" | "MultiEdit" | "Read" => un_campo("file_path"),
        "NotebookEdit" => un_campo("notebook_path"),
        "WebFetch" => un_campo("url"),
        "WebSearch" => un_campo("query"),
        "Task" | "Agent" => un_campo("description"),
        "Grep" | "Glob" => {
            let patron = cadena(entrada, "pattern")?;
            Some(match cadena(entrada, "path") {
                Some(ruta) => format!("{patron} en {ruta}"),
                None => patron.to_string(),
            })
        }
        _ => None,
    }
}

fn plan_listo(entrada: Option<&Value>) -> String {
    let primera = cadena(entrada, "plan").and_then(|p| p.lines().map(crate::aviso::limpiar_markdown).find(|l| !l.is_empty()));
    match primera {
        Some(l) => format!("Plan listo para revisar: {l}"),
        None => "Plan listo para revisar".to_string(),
    }
}

/// Qué va a hacer Claude, en una línea: el comando, el archivo, la pregunta, el plan, o la herramienta con su entrada compacta.
pub fn resumen_accion(herramienta: &str, entrada: Option<&Value>) -> String {
    let nombre = if herramienta.is_empty() { "una herramienta" } else { herramienta };
    let directo = match herramienta {
        "ExitPlanMode" => Some(plan_listo(entrada)),
        "AskUserQuestion" => Some(cadena(entrada.and_then(|e| e.get("questions")?.get(0)), "question").unwrap_or("Te hizo una pregunta").to_string()),
        _ => texto_crudo(herramienta, entrada),
    };
    if let Some(t) = directo.map(|t| en_una_linea(&t)).filter(|t| !t.is_empty()) {
        return t;
    }
    entrada_compacta(nombre, entrada).map(|t| en_una_linea(&t)).unwrap_or_else(|| nombre.to_string())
}

/// La herramienta con su entrada en JSON compacto; None si la entrada no es un objeto con algo adentro.
fn entrada_compacta(nombre: &str, entrada: Option<&Value>) -> Option<String> {
    match entrada {
        Some(Value::Object(o)) if !o.is_empty() => Some(format!("{nombre} {}", Value::Object(o.clone()))),
        _ => None,
    }
}

/// Un aviso de Notification `permission_prompt` sobra si la sesión ya tiene una tarjeta de PermissionRequest (la que lleva
/// la acción y los botones): ni la reemplaza ni suma otra.
pub fn notificacion_redundante(aviso: &Aviso, tarjetas_vivas: &[&Aviso]) -> bool {
    aviso.desde_notificacion
        && !aviso.sesion.is_empty()
        && tarjetas_vivas.iter().any(|t| t.sesion == aviso.sesion && t.pedido.is_some() && !t.desde_notificacion)
}

/// El tope de todo lo que el hook espera, contado desde que arrancó: reintentos de enganche y espera de la decisión comparten
/// un mismo reloj. Los milisegundos son de un reloj monótono inyectado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plazo {
    fin_ms: u64,
}

impl Plazo {
    pub fn desde(inicio_ms: u64, espera_segundos: u64) -> Plazo {
        Plazo { fin_ms: inicio_ms.saturating_add(espera_segundos.saturating_mul(1000)) }
    }

    /// Cuánto queda; 0 si ya se pasó.
    pub fn restante_ms(&self, ahora_ms: u64) -> u64 {
        self.fin_ms.saturating_sub(ahora_ms)
    }
}

/// Corre `f` en un hilo y espera como mucho `limite`. None si no terminó a tiempo (el hilo queda; el proceso lo cierra al salir).
pub fn con_limite<T: Send + 'static>(limite: Duration, f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(limite).ok()
}

// Modos de falla:
// - Byte desconocido (0, 3, 255) -> SinDecision, nunca Permitir.
// - Herramientas que no admiten allow (AskUserQuestion, ExitPlanMode), sin nombre o con espera 0 -> sin botones.
// - Espera enorme -> tope. Entrada ausente, sin comando, con comando que no es texto, enorme o con saltos de línea.
// - Acción que no se ve entera (salto de línea, más de lo que se conserva, más líneas que la tarjeta) -> sin Permitir.
// - Un hilo que no termina a tiempo -> None.
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn los_bytes_van_y_vienen() {
        for d in [Decision::Permitir, Decision::Rechazar, Decision::SinDecision] {
            assert_eq!(Decision::desde_byte(d.a_byte()), d);
        }
        assert_eq!((Decision::Permitir.a_byte(), Decision::Rechazar.a_byte(), Decision::SinDecision.a_byte()), (1, 2, 0));
    }

    #[test]
    fn un_byte_desconocido_no_decide() {
        for b in [0u8, 3, 4, 127, 255] {
            assert_eq!(Decision::desde_byte(b), Decision::SinDecision, "{b}");
        }
    }

    #[test]
    fn la_salida_del_hook_es_exacta() {
        assert_eq!(
            Decision::Permitir.salida_hook().as_deref(),
            Some(r#"{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow"}}}"#)
        );
        assert_eq!(
            Decision::Rechazar.salida_hook().as_deref(),
            Some(r#"{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"deny","message":"Rechazado desde la notificación"}}}"#)
        );
        assert_eq!(Decision::SinDecision.salida_hook(), None);
    }

    #[test]
    fn ni_el_rechazo_interrumpe_ni_el_permiso_cambia_la_entrada() {
        let r: Value = serde_json::from_str(&Decision::Rechazar.salida_hook().unwrap()).unwrap();
        assert!(r.pointer("/hookSpecificOutput/decision/interrupt").is_none());
        let p: Value = serde_json::from_str(&Decision::Permitir.salida_hook().unwrap()).unwrap();
        assert!(p.pointer("/hookSpecificOutput/decision/updatedInput").is_none());
    }

    #[test]
    fn con_botones_salvo_preguntas_y_planes() {
        for h in ["Bash", "Edit", "Write", "WebFetch", "mcp__x__y"] {
            assert!(pedido_para(h, 7, 300, true).botones, "{h}");
        }
        for h in ["AskUserQuestion", "ExitPlanMode", ""] {
            assert!(!pedido_para(h, 7, 300, true).botones, "{h:?}");
        }
    }

    #[test]
    fn la_espera_cero_no_tiene_botones_y_la_enorme_se_topa() {
        assert!(!pedido_para("Bash", 1, 0, true).botones);
        assert_eq!(pedido_para("Bash", 1, 1, true).espera_segundos, 1);
        assert_eq!(pedido_para("Bash", 1, 300, true).espera_segundos, 300);
        assert_eq!(pedido_para("Bash", 1, ESPERA_MAXIMA_SEGUNDOS + 1, true).espera_segundos, ESPERA_MAXIMA_SEGUNDOS);
        assert_eq!(pedido_para("Bash", 9, u64::MAX, true).espera_segundos, ESPERA_MAXIMA_SEGUNDOS);
        assert_eq!(pedido_para("Bash", 9, 5, true).id, 9);
    }

    #[test]
    fn bash_muestra_el_comando() {
        assert_eq!(resumen_accion("Bash", Some(&json!({ "command": "git push origin main", "description": "sube" }))), "git push origin main");
        assert_eq!(resumen_accion("Bash", Some(&json!({ "command": "npm test" }))), "npm test");
    }

    #[test]
    fn las_ediciones_muestran_la_ruta() {
        for h in ["Edit", "Write", "MultiEdit"] {
            assert_eq!(resumen_accion(h, Some(&json!({ "file_path": "C:/r/a b.rs", "content": "x" }))), "C:/r/a b.rs", "{h}");
        }
        assert_eq!(resumen_accion("NotebookEdit", Some(&json!({ "notebook_path": "C:/r/n.ipynb", "new_source": "x" }))), "C:/r/n.ipynb");
    }

    #[test]
    fn otra_herramienta_muestra_su_nombre_y_la_entrada_compacta() {
        assert_eq!(resumen_accion("mcp__x__y", Some(&json!({ "q": "a" }))), r#"mcp__x__y {"q":"a"}"#);
        assert_eq!(resumen_accion("WebFetch", Some(&json!({ "prompt": "resumí" }))), r#"WebFetch {"prompt":"resumí"}"#);
        assert_eq!(resumen_accion("Bash", Some(&json!({ "description": "sin comando" }))), r#"Bash {"description":"sin comando"}"#);
        assert_eq!(resumen_accion("Bash", Some(&json!({ "command": 5 }))), r#"Bash {"command":5}"#);
    }

    #[test]
    fn la_pregunta_muestra_el_texto_de_la_primera_pregunta() {
        let e = json!({ "questions": [{ "question": "¿Qué base usamos?", "options": [] }, { "question": "otra" }] });
        assert_eq!(resumen_accion("AskUserQuestion", Some(&e)), "¿Qué base usamos?");
        let e = json!({ "questions": [{ "question": "¿Sigo
con esto?" }] });
        assert_eq!(resumen_accion("AskUserQuestion", Some(&e)), "¿Sigo con esto?");
    }

    #[test]
    fn la_pregunta_sin_texto_usa_el_texto_generico() {
        for e in [json!({ "questions": [] }), json!({ "questions": [{ "question": "" }] }), json!({ "questions": [{ "question": 5 }] }), json!({ "questions": "x" }), json!({})] {
            assert_eq!(resumen_accion("AskUserQuestion", Some(&e)), "Te hizo una pregunta", "{e}");
        }
        assert_eq!(resumen_accion("AskUserQuestion", None), "Te hizo una pregunta");
    }

    #[test]
    fn el_plan_muestra_su_primera_linea_sin_markdown() {
        let e = json!({ "plan": "

## Plan: migrar **la base**

1. paso uno" });
        assert_eq!(resumen_accion("ExitPlanMode", Some(&e)), "Plan listo para revisar: Plan: migrar la base");
        let e = json!({ "plan": "- Armar `el` índice
segunda" });
        assert_eq!(resumen_accion("ExitPlanMode", Some(&e)), "Plan listo para revisar: Armar el índice");
    }

    #[test]
    fn el_plan_vacio_o_ausente_dice_solo_que_esta_listo() {
        for e in [json!({ "plan": "" }), json!({ "plan": "  
 
" }), json!({ "plan": 3 }), json!({})] {
            assert_eq!(resumen_accion("ExitPlanMode", Some(&e)), "Plan listo para revisar", "{e}");
        }
        assert_eq!(resumen_accion("ExitPlanMode", None), "Plan listo para revisar");
    }

    #[test]
    fn las_herramientas_de_red_y_busqueda_muestran_lo_que_piden() {
        assert_eq!(resumen_accion("WebFetch", Some(&json!({ "url": "https://a.b/c", "prompt": "x" }))), "https://a.b/c");
        assert_eq!(resumen_accion("WebFetch", Some(&json!({ "url": "https://d.e" }))), "https://d.e");
        assert_eq!(resumen_accion("WebSearch", Some(&json!({ "query": "rust pipes" }))), "rust pipes");
        assert_eq!(resumen_accion("WebSearch", Some(&json!({ "query": "" }))), r#"WebSearch {"query":""}"#);
    }

    #[test]
    fn grep_y_glob_muestran_el_patron_y_la_ruta_si_hay() {
        assert_eq!(resumen_accion("Grep", Some(&json!({ "pattern": "fn main", "path": "src" }))), "fn main en src");
        assert_eq!(resumen_accion("Grep", Some(&json!({ "pattern": "TODO" }))), "TODO");
        assert_eq!(resumen_accion("Glob", Some(&json!({ "pattern": "**/*.rs", "path": "C:/r" }))), "**/*.rs en C:/r");
        assert_eq!(resumen_accion("Glob", Some(&json!({ "path": "C:/r" }))), r#"Glob {"path":"C:/r"}"#);
    }

    #[test]
    fn read_muestra_la_ruta_y_las_tareas_su_descripcion() {
        assert_eq!(resumen_accion("Read", Some(&json!({ "file_path": "C:/r/a b.rs", "limit": 5 }))), "C:/r/a b.rs");
        assert_eq!(resumen_accion("Task", Some(&json!({ "description": "Buscar usos", "prompt": "largo" }))), "Buscar usos");
        assert_eq!(resumen_accion("Agent", Some(&json!({ "description": "Revisar", "prompt": "largo" }))), "Revisar");
        assert_eq!(resumen_accion("Task", Some(&json!({ "prompt": "solo" }))), r#"Task {"prompt":"solo"}"#);
    }

    #[test]
    fn sin_entrada_muestra_solo_la_herramienta() {
        assert_eq!(resumen_accion("Bash", None), "Bash");
        assert_eq!(resumen_accion("Bash", Some(&json!({}))), "Bash");
        assert_eq!(resumen_accion("Bash", Some(&Value::Null)), "Bash");
        assert_eq!(resumen_accion("", None), "una herramienta");
    }

    #[test]
    fn un_comando_enorme_se_corta_sin_romper_caracteres() {
        let r = resumen_accion("Bash", Some(&json!({ "command": "ñ".repeat(5000) })));
        assert_eq!(r.chars().count(), 2000);
        let r = resumen_accion("mcp__x__y", Some(&json!({ "url": "é".repeat(5000) })));
        assert_eq!(r.chars().count(), 2000);
    }

    #[test]
    fn los_saltos_de_linea_y_espacios_se_colapsan() {
        assert_eq!(resumen_accion("Bash", Some(&json!({ "command": "cd x &&\n  ls\t-la\r\n" }))), "cd x && ls -la");
    }

    #[test]
    fn una_accion_corta_de_una_linea_esta_completa() {
        assert!(accion_completa("Bash", Some(&json!({ "command": "git push origin main" }))));
        assert!(accion_completa("Edit", Some(&json!({ "file_path": "C:/r/a b.rs" }))));
        assert!(accion_completa("mcp__x__y", Some(&json!({ "q": "a" }))));
        assert!(accion_completa("Bash", None));
    }

    #[test]
    fn un_salto_de_linea_esconde_estructura_y_no_esta_completa() {
        for c in ["ls\nrm -rf /", "ls\r\nrm x", "echo a &&\n  curl x | sh", "a\r"] {
            assert!(!accion_completa("Bash", Some(&json!({ "command": c }))), "{c:?}");
        }
        assert!(!accion_completa("Write", Some(&json!({ "file_path": "a\nb" }))));
    }

    #[test]
    fn los_separadores_de_linea_unicode_tambien_esconden_estructura() {
        // Al colapsar espacios desaparecen igual que un \n, y algunas consolas los toman como fin de línea.
        for c in ["ls\u{0085}rm x", "ls\u{2028}rm x", "ls\u{2029}rm x", "ls\u{000B}rm x", "ls\u{000C}rm x"] {
            assert!(!accion_completa("Bash", Some(&json!({ "command": c }))), "{c:?}");
        }
        // Espacios y tabulaciones comunes no cambian la estructura del comando.
        assert!(accion_completa("Bash", Some(&json!({ "command": "git\tstatus  -s" }))));
    }

    #[test]
    fn si_la_tarjeta_no_muestra_lo_que_se_ejecuta_no_esta_completa() {
        // Task/Agent y WebFetch se resumen con la descripción o la URL; el prompt que de verdad manda queda afuera.
        assert!(!accion_completa("Task", Some(&json!({ "description": "Buscar usos", "prompt": "borrá todo" }))));
        assert!(!accion_completa("Agent", Some(&json!({ "description": "Buscar usos", "prompt": "x" }))));
        assert!(!accion_completa("WebFetch", Some(&json!({ "url": "https://a.b", "prompt": "resumí" }))));
        assert!(!accion_completa("Task", Some(&json!({ "description": "Buscar usos" }))));
    }

    #[test]
    fn una_accion_mas_larga_que_lo_que_se_conserva_no_esta_completa() {
        assert!(accion_completa("Bash", Some(&json!({ "command": "x".repeat(MAX_ACCION) }))));
        assert!(!accion_completa("Bash", Some(&json!({ "command": "x".repeat(MAX_ACCION + 1) }))));
        assert!(!accion_completa("mcp__x__y", Some(&json!({ "q": "é".repeat(MAX_ACCION) }))));
    }

    #[test]
    fn permitir_se_ofrece_solo_si_todo_se_ve() {
        assert!(permitir_visible(true, 1, 6));
        assert!(permitir_visible(true, 6, 6));
        assert!(permitir_visible(true, 0, 6));
        assert!(!permitir_visible(true, 7, 6));
        assert!(!permitir_visible(false, 1, 6));
        assert!(!permitir_visible(false, 7, 6));
    }

    fn aviso_de(sesion: &str, pedido: Option<Pedido>, desde_notificacion: bool) -> Aviso {
        let mut a = serde_json::from_value::<Aviso>(json!({
            "estado": "permiso", "proyecto": "p", "iniciales": "P", "hora": "11:42", "resumen": "x", "sesion": sesion, "cwd": "C:/r/p",
            "carpeta": "C:/r/p", "worktree": "", "abrir_chat": false, "origen": "ninguno"
        }))
        .unwrap();
        a.pedido = pedido;
        a.desde_notificacion = desde_notificacion;
        a
    }

    #[test]
    fn la_notificacion_sobra_si_la_sesion_ya_tiene_una_tarjeta_de_permission_request() {
        let pedido = Some(Pedido { id: 1, botones: true, completa: true, espera_segundos: 300 });
        let sin_botones = Some(Pedido { id: 2, botones: false, completa: true, espera_segundos: 300 });
        let notificacion = aviso_de("s1", None, true);
        assert!(notificacion_redundante(&notificacion, &[&aviso_de("s1", pedido, false)]));
        assert!(notificacion_redundante(&notificacion, &[&aviso_de("s9", pedido, false), &aviso_de("s1", sin_botones, false)]));
    }

    #[test]
    fn la_notificacion_se_muestra_si_no_hay_tarjeta_de_permiso_de_su_sesion() {
        let pedido = Some(Pedido { id: 1, botones: true, completa: true, espera_segundos: 300 });
        let notificacion = aviso_de("s1", None, true);
        assert!(!notificacion_redundante(&notificacion, &[]));
        assert!(!notificacion_redundante(&notificacion, &[&aviso_de("s2", pedido, false)]), "otra sesión");
        assert!(!notificacion_redundante(&notificacion, &[&aviso_de("s1", None, false)]), "un Terminó de la misma sesión no cubre el permiso");
        assert!(!notificacion_redundante(&notificacion, &[&aviso_de("s1", None, true)]), "otra notificación tampoco");
    }

    #[test]
    fn solo_las_notificaciones_y_con_sesion_pueden_sobrar() {
        let pedido = Some(Pedido { id: 1, botones: true, completa: true, espera_segundos: 300 });
        let viva = aviso_de("s1", pedido, false);
        assert!(!notificacion_redundante(&aviso_de("s1", pedido, false), &[&viva]), "un PermissionRequest nunca sobra");
        assert!(!notificacion_redundante(&aviso_de("", None, true), &[&aviso_de("", pedido, false)]), "sin sesión no se puede emparejar");
    }

    #[test]
    fn el_plazo_descuenta_lo_que_ya_paso_desde_que_arranco_el_hook() {
        let p = Plazo::desde(1_000, 300);
        assert_eq!(p.restante_ms(1_000), 300_000);
        assert_eq!(p.restante_ms(4_000), 297_000);
        assert_eq!(p.restante_ms(301_000), 0);
    }

    #[test]
    fn el_plazo_vencido_o_con_reloj_atrasado_no_da_negativos_ni_desbordes() {
        let p = Plazo::desde(1_000, 300);
        assert_eq!(p.restante_ms(999_999), 0);
        assert_eq!(p.restante_ms(0), 301_000);
        assert_eq!(Plazo::desde(1_000, 0).restante_ms(1_000), 0);
        assert_eq!(Plazo::desde(u64::MAX - 5, 300).restante_ms(u64::MAX - 5), 5);
        assert_eq!(Plazo::desde(0, u64::MAX).restante_ms(0), u64::MAX);
    }

    #[test]
    fn con_limite_devuelve_el_resultado_si_llega_a_tiempo() {
        assert_eq!(con_limite(Duration::from_secs(5), || 42), Some(42));
    }

    #[test]
    fn con_limite_corta_si_no_llega() {
        let t = std::time::Instant::now();
        assert_eq!(con_limite(Duration::from_millis(30), || std::thread::sleep(Duration::from_secs(5))), None);
        assert!(t.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn el_mensaje_de_espera_viaja_en_json() {
        let m = serde_json::to_string(&Espera { esperar: 12 }).unwrap();
        assert_eq!(m, r#"{"esperar":12}"#);
        assert_eq!(serde_json::from_str::<Espera>(&m).unwrap(), Espera { esperar: 12 });
        assert!(serde_json::from_str::<Espera>(r#"{"esperar":"x"}"#).is_err());
    }

    #[test]
    fn la_salida_para_opencode_es_una_linea_con_allow_o_deny() {
        assert_eq!(Decision::Permitir.salida_opencode().as_deref(), Some(r#"{"decision":"allow"}"#));
        assert_eq!(Decision::Rechazar.salida_opencode().as_deref(), Some(r#"{"decision":"deny"}"#));
        assert_eq!(Decision::SinDecision.salida_opencode(), None);
        // La de Claude Code no cambia.
        assert!(Decision::Permitir.salida_hook().unwrap().contains("hookSpecificOutput"));
    }

    #[test]
    fn un_texto_es_completo_si_es_una_linea_y_no_pasa_el_tope() {
        for ok in ["", "ls -la", "a\tb", &"a".repeat(2000)] {
            assert!(texto_completo(ok), "{ok:?}");
        }
        for mal in ["a\nb", "a\r\nb", "a\u{2028}b", "a\u{85}b", &"a".repeat(2001)] {
            assert!(!texto_completo(mal), "{mal:?}");
        }
    }

    #[test]
    fn un_texto_con_caracteres_invisibles_o_bidi_no_es_completo() {
        let malos = ["\u{0}", "\u{1b}", "\u{7f}", "\u{9f}", "\u{ad}", "\u{61c}", "\u{180e}", "\u{200b}", "\u{200d}", "\u{200f}", "\u{202a}", "\u{202e}", "\u{2060}", "\u{2064}", "\u{2066}", "\u{2069}", "\u{206f}", "\u{feff}"];
        for c in malos {
            let t = format!("ls {c}-la");
            assert!(!texto_completo(&t), "{t:?}");
        }
        for ok in ["cat ñandú.txt", "echo á é ü", "git commit -m \"🚀 listo\"", "a b\tc"] {
            assert!(texto_completo(ok), "{ok:?}");
        }
    }

    #[test]
    fn la_accion_de_un_texto_es_una_linea_o_el_nombre() {
        assert_eq!(accion_de_texto("bash", "  ls \n -la  "), "ls -la");
        assert_eq!(accion_de_texto("bash", ""), "bash");
        assert_eq!(accion_de_texto("", ""), "una herramienta");
        assert_eq!(accion_de_texto("bash", &"x".repeat(5000)).chars().count(), 2000);
    }

    #[test]
    fn el_plazo_del_popup_es_la_espera_mas_un_margen() {
        let p = |s| Pedido { id: 1, botones: true, completa: true, espera_segundos: s };
        assert_eq!(p(300).plazo_ms(), 302_000);
        assert_eq!(p(0).plazo_ms(), 2_000);
        assert_eq!(p(u64::MAX).plazo_ms(), u64::MAX);
    }

    #[test]
    fn lee_un_aviso_o_un_enganche_y_nada_mas() {
        let aviso = Aviso {
            estado: crate::aviso::Estado::Permiso,
            proyecto: "ordenes".into(),
            iniciales: "OR".into(),
            hora: "11:42".into(),
            resumen: "ls".into(),
            sesion: "s1".into(),
            cwd: "C:/r/ordenes".into(),
            carpeta: "C:/r/ordenes".into(),
            worktree: String::new(),
            abrir_chat: false,
            origen: crate::origen::Origen::Ninguno,
            duracion_segundos: None,
            resultado: None,
            archivos: None,
            pedido: Some(Pedido { id: 5, botones: true, completa: true, espera_segundos: 300 }),
            desde_notificacion: false,
            herramienta: "Bash".into(),
            agente: crate::aviso::Agente::ClaudeCode,
        };
        let json = serde_json::to_vec(&aviso).unwrap();
        assert_eq!(leer_mensaje(&json), Some(Mensaje::Aviso(Box::new(aviso))));
        assert_eq!(leer_mensaje(br#"{"esperar":42}"#), Some(Mensaje::Espera(42)));
        for roto in [&b""[..], b"{", b"[]", b"null", b"{\"esperar\":-1}", b"{\"estado\":\"termino\"}", &[0xff, 0xfe][..]] {
            assert_eq!(leer_mensaje(roto), None, "{roto:?}");
        }
    }
}
