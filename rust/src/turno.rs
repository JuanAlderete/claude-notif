//! Duración de un turno: desde el último pedido de la persona hasta ahora, leída del transcript.

use serde_json::Value;
use std::collections::HashSet;

fn bisiesto(a: i64) -> bool {
    a % 4 == 0 && (a % 100 != 0 || a % 400 == 0)
}

fn dias_del_mes(a: i64, m: i64) -> i64 {
    match m {
        2 if bisiesto(a) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Días desde 1970-01-01 de una fecha válida (calendario gregoriano proléptico).
fn dias_desde_epoch(a: i64, m: i64, d: i64) -> i64 {
    let a = if m <= 2 { a - 1 } else { a };
    let era = a.div_euclid(400);
    let anio_de_era = a - era * 400;
    let dia_del_anio = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let dia_de_era = anio_de_era * 365 + anio_de_era / 4 - anio_de_era / 100 + dia_del_anio;
    era * 146_097 + dia_de_era - 719_468
}

/// Lee `n` dígitos ASCII exactos.
fn digitos(texto: &str, n: usize) -> Option<i64> {
    if texto.len() == n && texto.bytes().all(|b| b.is_ascii_digit()) { texto.parse().ok() } else { None }
}

/// "2026-11-30T14:03:12.345Z" -> milisegundos desde 1970. Solo UTC ("Z"): cualquier otra forma es desconocida.
pub fn parsear_iso_utc(texto: &str) -> Option<i64> {
    let cuerpo = texto.strip_suffix('Z')?;
    let (fecha, hora) = cuerpo.split_once('T')?;
    let (hora, fraccion) = match hora.split_once('.') {
        Some((h, f)) if !f.is_empty() && f.bytes().all(|b| b.is_ascii_digit()) => (h, f),
        Some(_) => return None,
        None => (hora, ""),
    };
    let mut f = fecha.split('-');
    let (anio, mes, dia) = (digitos(f.next()?, 4)?, digitos(f.next()?, 2)?, digitos(f.next()?, 2)?);
    let mut h = hora.split(':');
    let (hh, mm, ss) = (digitos(h.next()?, 2)?, digitos(h.next()?, 2)?, digitos(h.next()?, 2)?);
    if f.next().is_some() || h.next().is_some() {
        return None;
    }
    if !(1..=12).contains(&mes) || dia < 1 || dia > dias_del_mes(anio, mes) || hh > 23 || mm > 59 || ss > 59 {
        return None;
    }
    let ms: i64 = format!("{:0<3}", &fraccion[..fraccion.len().min(3)]).parse().ok()?;
    Some(((dias_desde_epoch(anio, mes, dia) * 24 + hh) * 60 + mm) * 60_000 + ss * 1000 + ms)
}

/// Un pedido real de la persona: `user`, fuera de sidechains, sin bloques `tool_result`.
fn es_pedido(linea: &Value) -> bool {
    if linea.get("type").and_then(Value::as_str) != Some("user") || linea.get("isSidechain").and_then(Value::as_bool) == Some(true) {
        return false;
    }
    // El resumen que deja una compactación lo escribe Claude Code, sin origen.
    if linea.get("isCompactSummary").and_then(Value::as_bool) == Some(true) {
        return false;
    }
    // Texto que Claude Code inyecta a mitad del turno (p. ej. una skill): isMeta y sin origen.
    // Un aviso con origen (un agente que termina) sí despierta a Claude y arranca el turno.
    if linea.get("isMeta").and_then(Value::as_bool) == Some(true) && linea.get("origin").is_none() {
        return false;
    }
    match linea.pointer("/message/content") {
        Some(Value::String(_)) => true,
        Some(Value::Array(bloques)) => !bloques.iter().any(|b| b.get("type").and_then(Value::as_str) == Some("tool_result")),
        _ => false,
    }
}

/// Las líneas del transcript que se pueden leer, en orden.
fn lineas_validas(transcript: &str) -> impl DoubleEndedIterator<Item = Value> + '_ {
    transcript.trim_start_matches('\u{feff}').lines().filter_map(|l| serde_json::from_str::<Value>(l).ok())
}

/// Sin `origin` (transcript viejo, SDK, comando) se toma como de la persona; con él, sólo "human" lo es.
fn es_de_la_persona(linea: &Value) -> bool {
    linea.get("origin").is_none_or(|o| o.get("kind").and_then(Value::as_str) == Some("human"))
}

/// Desde dónde se cuenta: el último pedido de la persona, para que un agente que despierta a Claude no reinicie la
/// cuenta. Sin ninguno, el último pedido que haya.
fn posicion_del_inicio(lineas: &[Value]) -> Option<usize> {
    lineas.iter().rposition(|l| es_pedido(l) && es_de_la_persona(l)).or_else(|| lineas.iter().rposition(es_pedido))
}

/// Instante (ms) desde el que se cuenta el turno, según el transcript JSONL.
pub fn inicio_del_turno(transcript: &str) -> Option<i64> {
    let lineas: Vec<Value> = lineas_validas(transcript).collect();
    parsear_iso_utc(lineas[posicion_del_inicio(&lineas)?].get("timestamp")?.as_str()?)
}

/// El título que Claude Code le puso a la ventana (último `ai-title` del transcript), si lo escribió. mintty lo muestra
/// con una marca adelante ("✳ ", "⠂ "); `origen::mismo_titulo` la ignora.
pub fn titulo_del_transcript(transcript: &str) -> Option<String> {
    let linea = lineas_validas(transcript).rev().find(|l| l.get("type").and_then(Value::as_str) == Some("ai-title"))?;
    let titulo = linea.get("aiTitle").and_then(Value::as_str)?.trim();
    (!titulo.is_empty()).then(|| titulo.to_string())
}

/// El último `ai-title`, leyendo la cola del transcript cada vez más grande (×4) hasta encontrarlo o haber leído todo.
/// `leer(max)` da los últimos `max` bytes y si con eso ya se leyó el archivo entero.
/// No lee más de `tope` bytes: sin `ai-title` en un transcript enorme, cada aviso leería el archivo entero.
pub fn titulo_leyendo_hacia_atras(leer: &dyn Fn(u64) -> Option<(String, bool)>, primera: u64, tope: u64) -> Option<String> {
    // Los tamaños a leer: `primera`, ×4, ... hasta `tope` inclusive. Es una serie finita por construcción: el
    // recorrido no puede quedar leyendo para siempre aunque el archivo no termine nunca de entrar.
    let tamanos = std::iter::successors(Some(primera.max(1).min(tope)), |&max| (max < tope).then(|| max.saturating_mul(4).min(tope)));
    for max in tamanos {
        let (cola, todo) = leer(max)?;
        if let Some(titulo) = titulo_del_transcript(&cola) {
            return Some(titulo);
        }
        if todo {
            return None;
        }
    }
    None
}

/// ¿El turno lo abrió la persona? Sólo entonces un turno corto se puede silenciar: lo está mirando. Un aviso de una
/// tarea o de un agente (`origin.kind` distinto de "human") abre el turno sin que la persona esté ahí. Sin `origin`
/// (transcript viejo) o sin pedido legible, queda como antes: true.
pub fn lo_inicio_la_persona(transcript: &str) -> bool {
    lineas_validas(transcript).rev().find(es_pedido).is_none_or(|pedido| es_de_la_persona(&pedido))
}

/// Cómo terminó el turno actual, según el transcript.
#[derive(Debug, PartialEq, Eq)]
pub struct ResumenTurno {
    /// El último `tool_result` del turno vino con `is_error: true`.
    pub fallo: bool,
    /// Archivos distintos que el turno editó o escribió.
    pub archivos: usize,
}

/// Resumen desde el inicio del turno, o None si no se encuentra ningún pedido (el que llama avisa igual).
pub fn resumen_del_turno(transcript: &str) -> Option<ResumenTurno> {
    let lineas: Vec<Value> = lineas_validas(transcript).collect();
    let desde = posicion_del_inicio(&lineas)? + 1;
    let mut fallo = false;
    let mut rutas = HashSet::new();
    for linea in lineas[desde..].iter().filter(|l| l.get("isSidechain").and_then(Value::as_bool) != Some(true)) {
        let Some(bloques) = linea.pointer("/message/content").and_then(Value::as_array) else { continue };
        for bloque in bloques {
            match bloque.get("type").and_then(Value::as_str) {
                Some("tool_result") => fallo = bloque.get("is_error").and_then(Value::as_bool) == Some(true),
                Some("tool_use") => rutas.extend(ruta_editada(bloque)),
                _ => {}
            }
        }
    }
    Some(ResumenTurno { fallo, archivos: rutas.len() })
}

/// La ruta que un `tool_use` de edición toca, sin espacios en los bordes. Nada si no edita o no trae ruta.
fn ruta_editada(bloque: &Value) -> Option<String> {
    if !matches!(bloque.get("name").and_then(Value::as_str)?, "Edit" | "Write" | "MultiEdit" | "NotebookEdit") {
        return None;
    }
    let entrada = bloque.get("input")?;
    let ruta = ["file_path", "notebook_path"].iter().find_map(|k| entrada.get(k)?.as_str())?.trim();
    (!ruta.is_empty()).then(|| ruta.to_string())
}

/// Segundos de turno desde su inicio hasta ahora; None si el inicio es futuro (el que llama avisa igual).
pub fn duracion_desde(inicio_ms: i64, ahora_ms: i64) -> Option<u64> {
    u64::try_from(ahora_ms.checked_sub(inicio_ms)?).ok().map(|ms| ms / 1000)
}

/// 45s / 4m 12s / 1h 05m
pub fn formatear(segundos: u64) -> String {
    match segundos {
        0..60 => format!("{segundos}s"),
        60..3600 => format!("{}m {:02}s", segundos / 60, segundos % 60),
        _ => format!("{}h {:02}m", segundos / 3600, (segundos % 3600) / 60),
    }
}

// Modos de falla:
// - Vacío: transcript vacío o sin líneas de usuario -> None.
// - Forma incorrecta: líneas rotas mezcladas con buenas; content ni string ni lista; timestamp no string.
// - Pedido falso: user con tool_result, o de sidechain, no cuentan como pedido.
// - Tiempo: sin milisegundos, con fracción larga, con offset o sin zona -> offset/sin zona desconocido;
//   fechas imposibles (mes 13, 30 de febrero); futuro (reloj atrás) -> None.
#[cfg(test)]
mod tests {
    use super::*;

    fn duracion_segundos(transcript: &str, ahora_ms: i64) -> Option<u64> {
        duracion_desde(inicio_del_turno(transcript)?, ahora_ms)
    }
    use serde_json::json;

    const T0: i64 = 1_796_047_392_000; // 2026-11-30T14:03:12Z

    #[test]
    fn parsea_instantes_conocidos() {
        assert_eq!(parsear_iso_utc("2026-11-30T14:03:12Z"), Some(T0));
        assert_eq!(parsear_iso_utc("2026-11-30T14:03:12.345Z"), Some(T0 + 345));
        assert_eq!(parsear_iso_utc("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parsear_iso_utc("2000-01-01T00:00:00Z"), Some(946_684_800_000));
        assert_eq!(parsear_iso_utc("1999-12-31T23:59:59Z"), Some(946_684_799_000));
    }

    #[test]
    fn respeta_bisiestos() {
        assert_eq!(parsear_iso_utc("2024-02-29T12:00:00Z"), Some(1_709_208_000_000));
        assert_eq!(parsear_iso_utc("2100-03-01T00:00:00Z"), Some(4_107_542_400_000));
        assert_eq!(parsear_iso_utc("2100-02-29T00:00:00Z"), None); // 2100 no es bisiesto
        assert_eq!(parsear_iso_utc("2026-02-29T00:00:00Z"), None);
    }

    #[test]
    fn la_fraccion_se_trunca_a_milisegundos() {
        assert_eq!(parsear_iso_utc("2026-11-30T14:03:12.5Z"), Some(T0 + 500));
        assert_eq!(parsear_iso_utc("2026-11-30T14:03:12.123456789Z"), Some(T0 + 123));
    }

    #[test]
    fn rechaza_lo_que_no_es_utc_o_esta_roto() {
        for malo in [
            "", "ayer", "2026-11-30", "2026-11-30T14:03:12", "2026-11-30T14:03:12+02:00", "2026-11-30T14:03:12-03:00",
            "2026-13-01T00:00:00Z", "2026-00-10T00:00:00Z", "2026-11-31T00:00:00Z", "2026-11-30T24:00:00Z",
            "2026-11-30T14:60:00Z", "2026-11-30T14:03:61Z", "2026-11-30T14:03:12.Z", "2026-11-30T14:03:12.xZ",
            "2026-11-30 14:03:12Z", "26-11-30T14:03:12Z", "2026-11-30T14:03:12ZZ", " 2026-11-30T14:03:12Z",
        ] {
            assert_eq!(parsear_iso_utc(malo), None, "{malo:?}");
        }
    }

    fn user(texto: Value, ts: &str) -> String {
        json!({ "type": "user", "timestamp": ts, "message": { "content": texto } }).to_string()
    }
    fn resultado(ts: &str) -> String {
        json!({ "type": "user", "timestamp": ts, "message": { "content": [{ "type": "tool_result", "content": "ok" }] } }).to_string()
    }
    fn asistente(ts: &str) -> String {
        json!({ "type": "assistant", "timestamp": ts, "message": { "content": [{ "type": "text", "text": "hola" }] } }).to_string()
    }
    fn unir(lineas: &[String]) -> String {
        lineas.join("\n")
    }

    /// Un pedido con `origin` (como los escribe Claude Code: `{"kind": ...}`).
    fn con_origen(origen: Value, ts: &str) -> String {
        json!({ "type": "user", "timestamp": ts, "origin": origen, "message": { "content": "aviso" } }).to_string()
    }

    // --- ¿lo inició la persona? (para silenciar un turno corto) ---

    #[test]
    fn un_pedido_escrito_por_la_persona_lo_inicio_ella() {
        assert!(lo_inicio_la_persona(&unir(&[con_origen(json!({ "kind": "human" }), "2026-11-30T14:03:12Z")])));
        // Transcript viejo, sin `origin`: como hasta ahora.
        assert!(lo_inicio_la_persona(&unir(&[user(json!("hacé esto"), "2026-11-30T14:03:12Z")])));
    }

    #[test]
    fn un_turno_que_abrio_un_agente_o_una_tarea_no_lo_inicio_la_persona() {
        for kind in ["task-notification", "peer", "algo-que-sume-claude-code"] {
            let t = unir(&[con_origen(json!({ "kind": kind }), "2026-11-30T14:03:12Z"), asistente("2026-11-30T14:03:14Z")]);
            assert!(!lo_inicio_la_persona(&t), "{kind}");
        }
    }

    #[test]
    fn decide_el_ultimo_pedido_y_no_un_tool_result() {
        let humano = con_origen(json!({ "kind": "human" }), "2026-11-30T14:00:00Z");
        let tarea = con_origen(json!({ "kind": "task-notification" }), "2026-11-30T14:03:12Z");
        assert!(!lo_inicio_la_persona(&unir(&[humano.clone(), asistente("2026-11-30T14:01:00Z"), tarea.clone(), resultado("2026-11-30T14:03:13Z")])));
        assert!(lo_inicio_la_persona(&unir(&[tarea, asistente("2026-11-30T14:03:20Z"), humano, resultado("2026-11-30T14:03:21Z")])));
    }

    #[test]
    fn un_origen_raro_no_es_de_la_persona() {
        // `origin` presente pero sin un `kind` "human" legible: no se puede decir que lo escribió la persona.
        for origen in [json!({}), json!({ "kind": 3 }), json!("human"), json!(null), json!({ "kind": "Human" })] {
            assert!(!lo_inicio_la_persona(&unir(&[con_origen(origen.clone(), "2026-11-30T14:03:12Z")])), "{origen}");
        }
    }

    #[test]
    fn sin_pedido_legible_queda_como_hasta_ahora() {
        // Sin pedido no hay inicio, y sin inicio el turno no se silencia: el valor sólo tiene que ser el de antes.
        for t in ["", "{roto", &unir(&[asistente("2026-11-30T14:03:12Z")])] {
            assert!(lo_inicio_la_persona(t), "{t:?}");
        }
    }

    #[test]
    fn el_inicio_es_el_ultimo_pedido_real() {
        let t = unir(&[
            user(json!("primero"), "2026-11-30T14:00:00Z"),
            asistente("2026-11-30T14:00:05Z"),
            user(json!("segundo"), "2026-11-30T14:03:12.000Z"),
            asistente("2026-11-30T14:03:30Z"),
        ]);
        assert_eq!(inicio_del_turno(&t), Some(T0));
        let solo = unir(&[user(json!("uno"), "2026-11-30T14:00:00Z")]);
        assert_eq!(inicio_del_turno(&solo), Some(T0 - 192_000));
    }

    #[test]
    fn el_pedido_puede_ser_lista_de_bloques_de_texto() {
        let t = unir(&[user(json!([{ "type": "text", "text": "hacé esto" }]), "2026-11-30T14:03:12Z")]);
        assert_eq!(inicio_del_turno(&t), Some(T0));
    }

    #[test]
    fn los_tool_result_no_son_pedidos() {
        let t = unir(&[
            user(json!("pedido"), "2026-11-30T14:03:12Z"),
            asistente("2026-11-30T14:03:20Z"),
            resultado("2026-11-30T14:05:00Z"),
            resultado("2026-11-30T14:06:00Z"),
        ]);
        assert_eq!(inicio_del_turno(&t), Some(T0));
        assert_eq!(inicio_del_turno(&unir(&[resultado("2026-11-30T14:05:00Z")])), None);
    }

    #[test]
    fn un_tool_result_mezclado_con_texto_tampoco_es_pedido() {
        let mixto = json!({ "type": "user", "timestamp": "2026-11-30T14:09:00Z",
            "message": { "content": [{ "type": "text", "text": "x" }, { "type": "tool_result", "content": "y" }] } })
        .to_string();
        let t = unir(&[user(json!("pedido"), "2026-11-30T14:03:12Z"), mixto]);
        assert_eq!(inicio_del_turno(&t), Some(T0));
    }

    #[test]
    fn los_pedidos_de_sidechain_no_cuentan() {
        let lateral = json!({ "type": "user", "isSidechain": true, "timestamp": "2026-11-30T14:09:00Z", "message": { "content": "sub" } }).to_string();
        let t = unir(&[user(json!("pedido"), "2026-11-30T14:03:12Z"), lateral.clone()]);
        assert_eq!(inicio_del_turno(&t), Some(T0));
        assert_eq!(inicio_del_turno(&lateral), None);
        let falso = json!({ "type": "user", "isSidechain": false, "timestamp": "2026-11-30T14:03:12Z", "message": { "content": "ok" } }).to_string();
        assert_eq!(inicio_del_turno(&falso), Some(T0));
    }

    #[test]
    fn el_texto_inyectado_a_mitad_del_turno_no_es_un_pedido() {
        // Claude Code escribe el contenido de una skill como `user` con isMeta y sin origin.
        let skill = json!({ "type": "user", "isMeta": true, "timestamp": "2026-11-30T14:09:00Z",
            "message": { "content": [{ "type": "text", "text": "Base directory for this skill: ..." }] } }).to_string();
        let t = unir(&[user(json!("pedido"), "2026-11-30T14:03:12Z"), skill.clone()]);
        assert_eq!(inicio_del_turno(&t), Some(T0));
        assert_eq!(inicio_del_turno(&skill), None);
    }

    // --- el punto de partida es el último pedido de la persona ---
    // Modos de falla:
    // - ORDER: avisos de agentes después del pedido (uno o varios) no mueven el inicio; un pedido nuevo sí.
    // - ABSENT: sin ningún pedido de la persona -> el último aviso, como antes.
    // - WRONG SHAPE: un `origin` ilegible no es de la persona; sin `origin` sí.
    // - DUPLICATE: un archivo editado antes y después del aviso cuenta una vez.

    #[test]
    fn un_aviso_de_agente_no_mueve_el_inicio_del_pedido() {
        for origen in [json!({ "kind": "task-notification" }), json!({ "kind": "peer" }), json!({}), json!(null)] {
            let t = unir(&[
                con_origen(json!({ "kind": "human" }), "2026-11-30T14:03:12Z"),
                con_origen(origen.clone(), "2026-11-30T14:10:00Z"),
                asistente("2026-11-30T14:11:00Z"),
                con_origen(origen.clone(), "2026-11-30T14:20:00Z"),
            ]);
            assert_eq!(inicio_del_turno(&t), Some(T0), "{origen}");
        }
        // Un pedido sin `origin` es de la persona, y el aviso `isMeta` tampoco lo tapa.
        let aviso = json!({ "type": "user", "isMeta": true, "origin": { "kind": "peer" }, "timestamp": "2026-11-30T14:09:00Z",
            "message": { "content": "terminó el agente" } }).to_string();
        assert_eq!(inicio_del_turno(&unir(&[user(json!("pedido"), "2026-11-30T14:03:12Z"), aviso])), Some(T0));
    }

    #[test]
    fn un_pedido_nuevo_de_la_persona_si_mueve_el_inicio() {
        let t = unir(&[
            con_origen(json!({ "kind": "human" }), "2026-11-30T13:00:00Z"),
            con_origen(json!({ "kind": "task-notification" }), "2026-11-30T13:30:00Z"),
            con_origen(json!({ "kind": "human" }), "2026-11-30T14:03:12Z"),
            con_origen(json!({ "kind": "task-notification" }), "2026-11-30T14:09:00Z"),
        ]);
        assert_eq!(inicio_del_turno(&t), Some(T0));
    }

    #[test]
    fn sin_pedido_de_la_persona_el_inicio_es_el_ultimo_aviso() {
        let t = unir(&[
            con_origen(json!({ "kind": "task-notification" }), "2026-11-30T13:00:00Z"),
            edita("/r/viejo.rs"),
            con_origen(json!({ "kind": "peer" }), "2026-11-30T14:03:12Z"),
            edita("/r/nuevo.rs"),
        ]);
        assert_eq!(inicio_del_turno(&t), Some(T0));
        assert_eq!(resumen_del_turno(&t).map(|r| r.archivos), Some(1));
    }

    #[test]
    fn los_archivos_y_el_fallo_cuentan_desde_el_pedido_de_la_persona() {
        let aviso = con_origen(json!({ "kind": "task-notification" }), "2026-11-30T14:09:00Z");
        let t = turno_con(&[edita("/r/a.rs"), edita("/r/b.rs"), res(Some(true)), aviso.clone(), edita("/r/a.rs")]);
        assert_eq!(resumen_del_turno(&t), Some(ResumenTurno { fallo: true, archivos: 2 }));
        let t = turno_con(&[res(Some(true)), aviso, edita("/r/c.rs"), res(Some(false))]);
        assert_eq!(resumen_del_turno(&t), Some(ResumenTurno { fallo: false, archivos: 1 }));
    }

    #[test]
    fn un_resumen_de_compactacion_no_es_un_pedido() {
        let compactado = json!({ "type": "user", "isCompactSummary": true, "timestamp": "2026-11-30T14:09:00Z",
            "message": { "content": "This session is being continued..." } }).to_string();
        let t = unir(&[con_origen(json!({ "kind": "human" }), "2026-11-30T14:03:12Z"), edita("/r/a.rs"), compactado.clone(), edita("/r/b.rs")]);
        assert_eq!((inicio_del_turno(&t), resumen_del_turno(&t).map(|r| r.archivos)), (Some(T0), Some(2)));
        assert_eq!(inicio_del_turno(&compactado), None);
        // Tampoco convierte en "de la persona" un turno que abrió un agente.
        let t = unir(&[con_origen(json!({ "kind": "peer" }), "2026-11-30T14:03:12Z"), compactado]);
        assert!(!lo_inicio_la_persona(&t));
    }

    #[test]
    fn lineas_rotas_o_ajenas_se_saltean() {
        let t = unir(&[
            user(json!("pedido"), "2026-11-30T14:03:12Z"),
            "{roto".into(),
            String::new(),
            "null".into(),
            json!({ "type": "summary" }).to_string(),
            json!({ "type": "user", "timestamp": "2026-11-30T14:03:12Z" }).to_string(),
            json!({ "type": "user", "message": { "content": 5 }, "timestamp": "2026-11-30T14:09:00Z" }).to_string(),
        ]);
        assert_eq!(inicio_del_turno(&t), Some(T0));
    }

    #[test]
    fn sin_pedidos_o_vacio_es_desconocido() {
        assert_eq!(inicio_del_turno(""), None);
        assert_eq!(inicio_del_turno("\n\n"), None);
        assert_eq!(inicio_del_turno(&asistente("2026-11-30T14:03:12Z")), None);
    }

    #[test]
    fn si_el_ultimo_pedido_tiene_timestamp_malo_es_desconocido_y_no_usa_uno_viejo() {
        let sin_ts = json!({ "type": "user", "message": { "content": "nuevo" } }).to_string();
        let t = unir(&[user(json!("viejo"), "2026-11-30T14:03:12Z"), sin_ts]);
        assert_eq!(inicio_del_turno(&t), None);
        let t = unir(&[user(json!("viejo"), "2026-11-30T14:03:12Z"), user(json!("nuevo"), "ayer")]);
        assert_eq!(inicio_del_turno(&t), None);
        let t = unir(&[user(json!("nuevo"), "2026-11-30T14:03:12+02:00")]);
        assert_eq!(inicio_del_turno(&t), None);
    }

    #[test]
    fn transcript_con_bom_o_crlf_igual_se_lee() {
        let t = format!("\u{feff}{}\r\n{}\r\n", user(json!("pedido"), "2026-11-30T14:03:12Z"), asistente("2026-11-30T14:04:00Z"));
        assert_eq!(inicio_del_turno(&t), Some(T0));
    }

    // --- título de la ventana ---

    #[test]
    fn el_titulo_de_la_ventana_es_el_ultimo_ai_title() {
        let t = unir(&[
            r#"{"type":"ai-title","aiTitle":"Viejo","sessionId":"s"}"#.into(),
            user(json!("pedido"), "2026-11-30T14:03:12Z"),
            r#"{"type":"ai-title","aiTitle":"Nuevo título","sessionId":"s"}"#.into(),
            "{roto".into(),
        ]);
        assert_eq!(titulo_del_transcript(&t), Some("Nuevo título".into()));
    }

    // #13 (revisión) · El título en turnos largos. Modos de falla:
    // - BOUNDARY: el `ai-title` quedó más atrás de la primera cola -> hay que leer más.
    // - ABSENT: no hay título en todo el archivo -> None, sin leer para siempre.
    // - COSTO: con el título en la primera cola se lee una sola vez.
    // - DEPENDENCY DOWN: leer falla -> None.
    /// Un lector falso sobre un texto: los últimos `max` bytes, cortados en un salto de línea, y si se leyó todo.
    fn lector<'a>(texto: &'a str, lecturas: &'a std::cell::Cell<u32>) -> impl Fn(u64) -> Option<(String, bool)> + 'a {
        move |max| {
            lecturas.set(lecturas.get() + 1);
            // Una regresión que no termine tiene que dar rojo, no colgar la suite.
            assert!(lecturas.get() <= 100, "la lectura hacia atrás no termina");
            let todo = max as usize >= texto.len();
            let cola = if todo { texto } else { &texto[texto.len() - max as usize..] };
            let cola = if todo { cola } else { cola.split_once('\n').map_or("", |(_, resto)| resto) };
            Some((cola.to_string(), todo))
        }
    }
    fn relleno(lineas: usize) -> Vec<String> {
        (0..lineas).map(|i| format!(r#"{{"type":"assistant","n":{i},"texto":"{}"}}"#, "x".repeat(100))).collect()
    }

    #[test]
    fn un_titulo_lejos_de_la_cola_se_encuentra_leyendo_mas() {
        let mut lineas = vec![r#"{"type":"ai-title","aiTitle":"Lejano"}"#.to_string()];
        lineas.extend(relleno(200));
        let t = unir(&lineas);
        let lecturas = std::cell::Cell::new(0);
        assert_eq!(titulo_leyendo_hacia_atras(&lector(&t, &lecturas), 1024, u64::MAX), Some("Lejano".into()));
        assert!(lecturas.get() > 1);
    }

    #[test]
    fn sin_titulo_en_todo_el_archivo_termina_sin_titulo() {
        let t = unir(&relleno(200));
        let lecturas = std::cell::Cell::new(0);
        assert_eq!(titulo_leyendo_hacia_atras(&lector(&t, &lecturas), 1024, u64::MAX), None);
        assert!(lecturas.get() < 10, "leyó {} veces", lecturas.get());
    }

    #[test]
    fn con_el_titulo_cerca_se_lee_una_sola_vez() {
        let mut lineas = relleno(200);
        lineas.push(r#"{"type":"ai-title","aiTitle":"Cerca"}"#.to_string());
        let t = unir(&lineas);
        let lecturas = std::cell::Cell::new(0);
        assert_eq!(titulo_leyendo_hacia_atras(&lector(&t, &lecturas), 1024, u64::MAX), Some("Cerca".into()));
        assert_eq!(lecturas.get(), 1);
    }

    #[test]
    fn la_lectura_hacia_atras_tiene_tope() {
        // Sin `ai-title` en un transcript enorme, cada aviso leería el archivo entero: se corta en el tope.
        let mut lineas = vec![r#"{"type":"ai-title","aiTitle":"Lejano"}"#.to_string()];
        lineas.extend(relleno(400));
        let t = unir(&lineas);
        let leido = std::cell::Cell::new(0u64);
        let lecturas = std::cell::Cell::new(0);
        let leer = |max: u64| {
            leido.set(leido.get().max(max));
            lector(&t, &lecturas)(max)
        };
        assert_eq!(titulo_leyendo_hacia_atras(&leer, 1024, 4096), None);
        assert!(leido.get() <= 4096, "leyó hasta {} bytes", leido.get());
    }

    #[test]
    fn si_leer_falla_no_hay_titulo() {
        assert_eq!(titulo_leyendo_hacia_atras(&|_| None, 1024, u64::MAX), None);
    }

    #[test]
    fn sin_ai_title_o_con_titulo_vacio_es_desconocido() {
        assert_eq!(titulo_del_transcript(""), None);
        assert_eq!(titulo_del_transcript("{roto"), None);
        let basura = unir(&[
            r#"{"type":"ai-title"}"#.into(),
            r#"{"type":"ai-title","aiTitle":"   "}"#.into(),
            r#"{"type":"ai-title","aiTitle":5}"#.into(),
        ]);
        assert_eq!(titulo_del_transcript(&basura), None);
    }

    #[test]
    fn la_duracion_es_ahora_menos_inicio() {
        let t = unir(&[user(json!("pedido"), "2026-11-30T14:03:12Z")]);
        assert_eq!(duracion_segundos(&t, T0 + 252_000), Some(252));
        assert_eq!(duracion_segundos(&t, T0 + 45_999), Some(45)); // se trunca
        assert_eq!(duracion_segundos(&t, T0), Some(0));
        assert_eq!(duracion_segundos(&t, T0 + 86_400_000 * 3), Some(259_200));
    }

    #[test]
    fn duracion_desconocida_si_el_reloj_va_atras_o_no_hay_pedido() {
        let t = unir(&[user(json!("pedido"), "2026-11-30T14:03:12Z")]);
        assert_eq!(duracion_segundos(&t, T0 - 1), None);
        assert_eq!(duracion_segundos("", T0), None);
        assert_eq!(duracion_segundos(&t, i64::MIN), None);
    }

    // --- resumen del turno ---

    fn uso(nombre: &str, input: Value) -> String {
        json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": "t", "name": nombre, "input": input }] } }).to_string()
    }
    fn edita(ruta: &str) -> String {
        uso("Edit", json!({ "file_path": ruta, "old_string": "a", "new_string": "b" }))
    }
    fn res(error: Option<bool>) -> String {
        let mut b = json!({ "type": "tool_result", "tool_use_id": "t", "content": "x" });
        if let Some(e) = error {
            b["is_error"] = json!(e);
        }
        json!({ "type": "user", "message": { "content": [b] } }).to_string()
    }
    fn turno_con(lineas: &[String]) -> String {
        let mut t = vec![user(json!("pedido"), "2026-11-30T14:03:12Z")];
        t.extend_from_slice(lineas);
        unir(&t)
    }
    fn resumen(lineas: &[String]) -> (bool, usize) {
        let r = resumen_del_turno(&turno_con(lineas)).expect("hay pedido");
        (r.fallo, r.archivos)
    }

    #[test]
    fn un_turno_sin_herramientas_no_fallo_ni_toco_archivos() {
        assert_eq!(resumen(&[asistente("2026-11-30T14:03:20Z")]), (false, 0));
        assert_eq!(resumen(&[]), (false, 0));
    }

    #[test]
    fn el_ultimo_tool_result_decide_si_fallo() {
        assert_eq!(resumen(&[uso("Bash", json!({})), res(Some(true)), uso("Bash", json!({})), res(Some(false))]).0, false);
        assert_eq!(resumen(&[uso("Bash", json!({})), res(Some(false)), uso("Bash", json!({})), res(Some(true))]).0, true);
        assert_eq!(resumen(&[res(Some(true))]).0, true);
        assert_eq!(resumen(&[res(Some(false))]).0, false);
    }

    #[test]
    fn un_tool_result_sin_is_error_o_con_is_error_raro_no_es_fallo() {
        assert_eq!(resumen(&[res(Some(true)), res(None)]).0, false);
        let raro = json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "is_error": "true" }] } }).to_string();
        assert_eq!(resumen(&[res(Some(true)), raro]).0, false);
    }

    #[test]
    fn en_un_mismo_mensaje_cuenta_el_ultimo_bloque_tool_result() {
        let dos = json!({ "type": "user", "message": { "content": [
            { "type": "tool_result", "is_error": true }, { "type": "tool_result", "is_error": false } ] } }).to_string();
        assert_eq!(resumen(&[dos]).0, false);
    }

    #[test]
    fn cuenta_archivos_distintos_de_las_herramientas_de_edicion() {
        let ls = [edita("/r/a.rs"), uso("Write", json!({ "file_path": "/r/b.rs", "content": "x" })),
            uso("MultiEdit", json!({ "file_path": "/r/c.rs", "edits": [] })), uso("NotebookEdit", json!({ "notebook_path": "/r/d.ipynb" }))];
        assert_eq!(resumen(&ls).1, 4);
        assert_eq!(resumen(&[edita("/r/a.rs"), edita("/r/b.rs")]).1, 2);
    }

    #[test]
    fn el_mismo_archivo_editado_muchas_veces_cuenta_uno() {
        assert_eq!(resumen(&[edita("/r/a.rs"), edita("/r/a.rs"), uso("Write", json!({ "file_path": "/r/a.rs" })), edita(" /r/a.rs ")]).1, 1);
    }

    #[test]
    fn rutas_con_espacios_y_distintas_son_distintas() {
        assert_eq!(resumen(&[edita("C:/Mis Proyectos/a b.rs"), edita("C:/Mis Proyectos/a b.rs"), edita("C:/Mis Proyectos/a  b.rs")]).1, 2);
    }

    #[test]
    fn las_herramientas_que_no_editan_no_cuentan() {
        assert_eq!(resumen(&[uso("Read", json!({ "file_path": "/r/a.rs" })), uso("Bash", json!({ "command": "ls" })), uso("Grep", json!({}))]).1, 0);
    }

    #[test]
    fn una_edicion_sin_ruta_o_con_ruta_rara_no_cuenta() {
        let ls = [uso("Edit", json!({})), uso("Edit", json!({ "file_path": 5 })), uso("Edit", json!({ "file_path": "  " })),
            uso("Edit", json!({ "file_path": null })), uso("Edit", Value::Null), edita("/r/ok.rs")];
        assert_eq!(resumen(&ls).1, 1);
    }

    #[test]
    fn las_llamadas_de_sidechain_se_ignoran() {
        let lateral_uso = json!({ "type": "assistant", "isSidechain": true, "message": { "content": [
            { "type": "tool_use", "name": "Edit", "input": { "file_path": "/r/sub.rs" } }] } }).to_string();
        let lateral_res = json!({ "type": "user", "isSidechain": true, "message": { "content": [
            { "type": "tool_result", "is_error": true }] } }).to_string();
        assert_eq!(resumen(&[edita("/r/a.rs"), res(Some(false)), lateral_uso, lateral_res]), (false, 1));
    }

    #[test]
    fn lo_anterior_al_pedido_del_turno_no_cuenta() {
        let t = unir(&[
            user(json!("viejo"), "2026-11-30T13:00:00Z"), edita("/r/viejo.rs"), res(Some(true)),
            user(json!("nuevo"), "2026-11-30T14:03:12Z"), edita("/r/nuevo.rs"),
        ]);
        let r = resumen_del_turno(&t).unwrap();
        assert_eq!((r.fallo, r.archivos), (false, 1));
    }

    #[test]
    fn el_texto_inyectado_a_mitad_del_turno_no_corta_el_turno() {
        let skill = json!({ "type": "user", "isMeta": true, "message": { "content": [{ "type": "text", "text": "Base directory" }] } }).to_string();
        assert_eq!(resumen(&[edita("/r/a.rs"), skill, edita("/r/b.rs")]).1, 2);
    }

    #[test]
    fn lineas_rotas_o_ajenas_no_rompen_el_resumen() {
        let ls = ["{roto".to_string(), String::new(), "null".into(), json!({ "type": "summary" }).to_string(), edita("/r/a.rs"),
            json!({ "type": "assistant", "message": { "content": "texto suelto" } }).to_string(),
            json!({ "type": "assistant", "message": { "content": [5, null, { "type": "tool_use" }] } }).to_string()];
        assert_eq!(resumen(&ls), (false, 1));
    }

    #[test]
    fn sin_pedido_el_resumen_es_desconocido() {
        assert_eq!(resumen_del_turno(""), None);
        assert_eq!(resumen_del_turno(&unir(&[edita("/r/a.rs"), res(Some(true))])), None);
        assert_eq!(resumen_del_turno("{roto"), None);
    }

    #[test]
    fn formato_de_duracion() {
        for (s, esperado) in [
            (0, "0s"), (1, "1s"), (45, "45s"), (59, "59s"), (60, "1m 00s"), (252, "4m 12s"), (3599, "59m 59s"),
            (3600, "1h 00m"), (3900, "1h 05m"), (7384, "2h 03m"), (90_000, "25h 00m"),
        ] {
            assert_eq!(formatear(s), esperado, "{s}");
        }
        assert_eq!(formatear(u64::MAX), format!("{}h {:02}m", u64::MAX / 3600, (u64::MAX % 3600) / 60));
    }
}
