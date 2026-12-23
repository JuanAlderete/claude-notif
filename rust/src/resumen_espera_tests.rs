// Modos de falla de la espera con varias tarjetas antes de que la persona vuelva:
// - Se pierde (la primera tarjeta mira solo el evento siguiente) o se cuenta solo desde la última.
// - Se cuenta dos veces; se mide el tope de 24 h o el día desde una tarjeta que no es la primera.
// - Se inventa una respuesta: nadie volvió todavía, o una pregunta emergente (sin inicio) en el medio.
// - No aplica: E/S y concurrencia (función pura sobre eventos ya leídos).
use super::*;

const MIN: i64 = 60_000;

fn t(iso: &str) -> i64 {
    turno::parsear_iso_utc(iso).unwrap()
}

/// Un evento con `ts` e `inicio` en minutos desde una base cualquiera.
fn ev(tipo: Estado, ts_min: i64, inicio_min: Option<i64>) -> Evento {
    Evento { ts: ts_min * MIN, sesion: "a".into(), proyecto: "p".into(), evento: tipo, duracion_s: None, resultado: None, inicio: inicio_min.map(|m| m * MIN), suprimido: false, agente: crate::aviso::Agente::ClaudeCode }
}

#[test]
fn una_segunda_tarjeta_no_corta_la_espera_de_la_primera() {
    // "Terminó" a los 100, otro aviso cierra un turno a los 140 (mismo pedido), la persona vuelve a los 160.
    let e = [ev(Estado::Termino, 100, Some(90)), ev(Estado::Termino, 140, Some(90)), ev(Estado::Termino, 170, Some(160))];
    assert_eq!(respuestas(&e), vec![(0, 3600)]);
}

#[test]
fn varias_tarjetas_con_un_permiso_en_el_medio_y_el_registro_desordenado_son_una_sola_espera() {
    let e = [
        ev(Estado::Termino, 130, Some(90)),
        ev(Estado::Termino, 200, Some(145)),
        ev(Estado::Termino, 100, Some(90)),
        ev(Estado::Permiso, 120, None),
        ev(Estado::Pregunta, 140, Some(90)),
    ];
    assert_eq!(respuestas(&e), vec![(2, 45 * 60)]);
}

#[test]
fn una_pregunta_al_final_del_turno_espera_igual_aunque_llegue_otra_tarjeta() {
    let e = [ev(Estado::Pregunta, 100, Some(90)), ev(Estado::Termino, 105, Some(90)), ev(Estado::Termino, 120, Some(112))];
    assert_eq!(respuestas(&e), vec![(0, 12 * 60)]);
}

#[test]
fn si_nadie_volvio_las_tarjetas_no_suman_espera() {
    let e = [ev(Estado::Termino, 100, Some(90)), ev(Estado::Termino, 140, Some(90))];
    assert!(respuestas(&e).is_empty());
}

#[test]
fn una_pregunta_emergente_sin_inicio_corta_la_cadena_y_abre_su_propia_espera() {
    let e = [ev(Estado::Termino, 100, Some(90)), ev(Estado::Termino, 110, Some(90)), ev(Estado::Pregunta, 120, None), ev(Estado::Termino, 140, Some(130))];
    assert_eq!(respuestas(&e), vec![(2, 600)]);
}

#[test]
fn el_tope_de_24_h_se_mide_desde_la_primera_tarjeta() {
    let hora = 60;
    let justo = [ev(Estado::Termino, 0, Some(-1)), ev(Estado::Termino, 20 * hora, Some(-1)), ev(Estado::Termino, 30 * hora, Some(24 * hora))];
    assert_eq!(respuestas(&justo), vec![(0, 86_400)]);
    // La segunda tarjeta está a 5 h de la vuelta, pero la espera ya lleva 25 h.
    let largo = [ev(Estado::Termino, 0, Some(-1)), ev(Estado::Termino, 20 * hora, Some(-1)), ev(Estado::Termino, 30 * hora, Some(25 * hora))];
    assert!(respuestas(&largo).is_empty());
}

#[test]
fn la_espera_cuenta_en_el_dia_de_la_primera_tarjeta() {
    let medianoche = t("2026-11-30T00:00:00Z");
    let en = |iso: &str, inicio: &str| Evento { ts: t(iso), inicio: Some(t(inicio)), ..ev(Estado::Termino, 0, None) };
    let e = [
        en("2026-11-29T23:50:00Z", "2026-11-29T23:00:00Z"),
        en("2026-11-30T00:10:00Z", "2026-11-29T23:00:00Z"),
        en("2026-11-30T00:40:00Z", "2026-11-30T00:20:00Z"),
    ];
    let hoy = resumir(&e, medianoche);
    assert_eq!((hoy[0].turnos, hoy[0].esperas.clone()), (2, vec![]));
    let dos = resumir(&e, medianoche - DIA_MS);
    assert_eq!((dos[0].turnos, dos[0].esperas.clone()), (3, vec![1800]));
}

#[test]
fn una_pregunta_emergente_contestada_en_el_turno_no_se_queda_con_el_termino_de_ese_turno() {
    // Pedido a los 100, pregunta emergente a los 101, el mismo turno termina a los 160 y la persona vuelve a los 165.
    let e = [ev(Estado::Pregunta, 101, None), ev(Estado::Termino, 160, Some(100)), ev(Estado::Termino, 170, Some(165))];
    assert_eq!(respuestas(&e), vec![(1, 300)]);
}

#[test]
fn un_turno_silenciado_no_abre_la_espera_de_la_tarjeta_que_llega_despues() {
    let silenciado = Evento { suprimido: true, ..ev(Estado::Termino, 10, Some(9)) };
    let e = [silenciado, ev(Estado::Termino, 40, Some(9)), ev(Estado::Termino, 70, Some(60))];
    assert_eq!(respuestas(&e), vec![(1, 1200)]);
}

#[test]
fn un_turno_silenciado_que_la_persona_contesta_sigue_contando_como_antes() {
    let silenciado = Evento { suprimido: true, ..ev(Estado::Termino, 10, Some(9)) };
    assert_eq!(respuestas(&[silenciado, ev(Estado::Termino, 20, Some(15))]), vec![(0, 300)]);
}
