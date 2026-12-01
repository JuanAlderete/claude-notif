//! Duración de un turno: desde el último pedido real de la persona hasta ahora, leída del transcript.

use serde_json::Value;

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

/// Instante (ms) del último pedido real de la persona en el transcript JSONL.
pub fn inicio_del_turno(transcript: &str) -> Option<i64> {
    transcript
        .trim_start_matches('\u{feff}')
        .lines()
        .rev()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(es_pedido)
        .and_then(|l| parsear_iso_utc(l.get("timestamp")?.as_str()?))
}

/// Segundos de turno, o None si no se puede saber (el que llama avisa igual).
pub fn duracion_segundos(transcript: &str, ahora_ms: i64) -> Option<u64> {
    let inicio = inicio_del_turno(transcript)?;
    u64::try_from(ahora_ms.checked_sub(inicio)?).ok().map(|ms| ms / 1000)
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

    #[test]
    fn un_aviso_con_origen_si_arranca_el_turno_aunque_sea_meta() {
        // El aviso de un agente en segundo plano despierta a Claude: es el inicio del turno.
        let aviso = json!({ "type": "user", "isMeta": true, "origin": { "kind": "peer" }, "timestamp": "2026-11-30T14:03:12Z",
            "message": { "content": "terminó el agente" } }).to_string();
        let t = unir(&[user(json!("pedido"), "2026-11-30T13:00:00Z"), aviso]);
        assert_eq!(inicio_del_turno(&t), Some(T0));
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
