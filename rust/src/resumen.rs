//! `claude-notif resumen [--dias N]`: cuánto esperó Claude por la persona, por proyecto.
//!
//! Tiempo de respuesta: de un "Terminó" o una pregunta al próximo pedido real de la persona en esa sesión. No se guarda en el
//! registro: se calcula acá con las líneas de la sesión, porque el primer Stop posterior a tu pedido trae su inicio.
//! Las tarjetas que se suman antes de que vuelvas son la misma espera, que arranca en la primera.
//! Así el hook no relee el registro y el cálculo se puede rehacer con cualquier ventana.

use crate::aviso::Estado;
use crate::registro::{DIA_MS, Evento};
use crate::turno;
use std::collections::BTreeMap;

/// Una espera de más de un día no es una respuesta: la persona dejó el chat.
const MAX_RESPUESTA_S: u64 = 86_400;

pub const USO: &str = "Uso: claude-notif resumen [--dias N]   (N entre 1 y 3650; sin --dias: hoy)";

/// Los argumentos que siguen a `resumen`: ninguno (hoy = 1) o `--dias N` con N de 1 a 3650.
pub fn dias_de_args(args: &[String]) -> Result<u32, ()> {
    match args {
        [] => Ok(1),
        [bandera, n] if bandera == "--dias" => n.parse::<u32>().ok().filter(|n| (1..=3650).contains(n)).ok_or(()),
        _ => Err(()),
    }
}

/// Mediana entera (en el par, el promedio de los dos del medio, truncado). None sin datos.
pub fn mediana(valores: &[u64]) -> Option<u64> {
    let mut v = valores.to_vec();
    v.sort_unstable();
    let medio = v.len() / 2;
    match v.len() {
        0 => None,
        n if n % 2 == 1 => Some(v[medio]),
        _ => Some(v[medio - 1] / 2 + v[medio] / 2 + (v[medio - 1] % 2 + v[medio] % 2) / 2),
    }
}

/// Para cada evento que esperaba a la persona (Terminó o pregunta), cuánto tardó en volver: (posición en `eventos`, segundos).
pub fn respuestas(eventos: &[Evento]) -> Vec<(usize, u64)> {
    let mut por_sesion: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, e) in eventos.iter().enumerate().filter(|(_, e)| !e.sesion.is_empty()) {
        por_sesion.entry(&e.sesion).or_default().push(i);
    }
    let mut salida = Vec::new();
    for indices in por_sesion.values_mut() {
        indices.sort_by_key(|&i| eventos[i].ts);
        // La tarjeta más vieja sin contestar: las que lleguen antes de que la persona vuelva no abren otra espera.
        // Un permiso no cuenta: no trae el inicio del turno.
        let mut abierta: Option<usize> = None;
        for &i in indices.iter().filter(|&&i| eventos[i].evento != Estado::Permiso) {
            if let (Some(a), Some(inicio)) = (abierta, eventos[i].inicio) {
                if inicio > eventos[a].ts {
                    let segundos = u64::try_from(inicio - eventos[a].ts).unwrap_or(0) / 1000;
                    if segundos <= MAX_RESPUESTA_S {
                        salida.push((a, segundos));
                    }
                } else if eventos[a].inicio.is_some() && !eventos[a].suprimido {
                    // Sigue contando desde el pedido de antes de la tarjeta: la persona todavía no volvió. Una pregunta
                    // emergente (sin inicio) o un turno silenciado (sin tarjeta) no dejan la espera abierta.
                    continue;
                }
            }
            abierta = Some(i);
        }
    }
    salida
}

/// Medianoche local del primer día de la ventana, en ms UTC. `offset_min` = minutos local − UTC.
pub fn inicio_de_ventana(ahora_ms: i64, offset_min: i64, dias: u32) -> i64 {
    let offset_ms = offset_min * 60_000;
    let medianoche_local = (ahora_ms + offset_ms).div_euclid(DIA_MS) * DIA_MS;
    medianoche_local - (i64::from(dias) - 1) * DIA_MS - offset_ms
}

#[derive(Debug, PartialEq, Eq)]
pub struct Fila {
    pub proyecto: String,
    pub turnos: usize,
    pub esperas: Vec<u64>,
}

impl Fila {
    pub fn total_s(&self) -> u64 {
        self.esperas.iter().sum()
    }
}

/// Una fila por proyecto con los turnos y las esperas de los eventos desde `desde_ms`. Más espera primero.
pub fn resumir(eventos: &[Evento], desde_ms: i64) -> Vec<Fila> {
    let espera_de: BTreeMap<usize, u64> = respuestas(eventos).into_iter().collect();
    let mut por_proyecto: BTreeMap<&str, Fila> = BTreeMap::new();
    for (i, e) in eventos.iter().enumerate().filter(|(_, e)| e.ts >= desde_ms && e.evento != Estado::Permiso) {
        let fila = por_proyecto.entry(&e.proyecto).or_insert_with(|| Fila { proyecto: e.proyecto.clone(), turnos: 0, esperas: vec![] });
        fila.turnos += 1;
        fila.esperas.extend(espera_de.get(&i));
    }
    let mut filas: Vec<Fila> = por_proyecto.into_values().collect();
    filas.sort_by(|a, b| b.total_s().cmp(&a.total_s()).then_with(|| a.proyecto.cmp(&b.proyecto)));
    filas
}

fn tiempo(segundos: Option<u64>) -> String {
    segundos.map_or("-".to_string(), turno::formatear)
}

pub fn mostrar(filas: &[Fila], dias: u32) -> String {
    let (titulo, vacio) = if dias == 1 {
        ("Hoy".to_string(), "Sin registros de hoy.".to_string())
    } else {
        (format!("Últimos {dias} días"), format!("Sin registros de los últimos {dias} días."))
    };
    if filas.is_empty() {
        return format!("{vacio}\n");
    }
    let todas: Vec<u64> = filas.iter().flat_map(|f| f.esperas.iter().copied()).collect();
    let fila_de = |f: &Fila| [f.proyecto.clone(), f.turnos.to_string(), tiempo((!f.esperas.is_empty()).then(|| f.total_s())), tiempo(mediana(&f.esperas))];
    let mut tabla = vec![["Proyecto".to_string(), "Turnos".into(), "Esperó por vos".into(), "Mediana".into()]];
    tabla.extend(filas.iter().map(fila_de));
    let total = Fila { proyecto: "Total".into(), turnos: filas.iter().map(|f| f.turnos).sum(), esperas: todas };
    tabla.push(fila_de(&total));
    let ancho = |c: usize| tabla.iter().map(|f| f[c].chars().count()).max().unwrap_or(0);
    let anchos = [ancho(0), ancho(1), ancho(2)];
    let mut salida = format!("{titulo}\n");
    for f in &tabla {
        let linea = format!("{:<a0$}  {:>a1$}  {:<a2$}  {}", f[0], f[1], f[2], f[3], a0 = anchos[0], a1 = anchos[1], a2 = anchos[2]);
        salida.push_str(linea.trim_end());
        salida.push('\n');
    }
    salida
}

// Modos de falla:
// - Argumentos: sin ellos = hoy; `--dias` sin número, 0, negativo, con letras, fuera de rango o con sobrantes -> uso, salida 1.
// - Registro vacío o sin nada en la ventana -> "Sin registros".
// - Respuesta: último evento de la sesión (nadie volvió), turno que no empezó después del evento (misma tanda), inicio
//   desconocido, negativa o de más de 24 h -> sin respuesta; un permiso en el medio se saltea; sesiones intercaladas no se mezclan.
// - Medianoche: la espera cuenta en el día del evento que la abrió, aunque la respuesta llegue pasada la medianoche.
// - Mediana: 0, 1, par e impar de valores.
#[cfg(test)]
mod tests {
    use super::*;

    fn t(iso: &str) -> i64 {
        turno::parsear_iso_utc(iso).unwrap()
    }

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    fn ev(sesion: &str, proyecto: &str, tipo: Estado, ts: i64, inicio: Option<i64>) -> Evento {
        Evento { ts, sesion: sesion.into(), proyecto: proyecto.into(), evento: tipo, duracion_s: None, resultado: None, inicio, suprimido: false, agente: crate::aviso::Agente::ClaudeCode }
    }

    #[test]
    fn los_argumentos_validos() {
        assert_eq!(dias_de_args(&[]), Ok(1));
        assert_eq!(dias_de_args(&args(&["--dias", "7"])), Ok(7));
        assert_eq!(dias_de_args(&args(&["--dias", "1"])), Ok(1));
        assert_eq!(dias_de_args(&args(&["--dias", "3650"])), Ok(3650));
    }

    #[test]
    fn los_argumentos_invalidos_piden_el_uso() {
        let malos: [&[&str]; 10] = [
            &["--dias"],
            &["--dias", "0"],
            &["--dias", "-3"],
            &["--dias", "x"],
            &["--dias", "3651"],
            &["--dias", "7", "extra"],
            &["7"],
            &["--dias", ""],
            &["--dias", "99999999999999999999"],
            &["--dia", "7"],
        ];
        for m in malos {
            assert_eq!(dias_de_args(&args(m)), Err(()), "{m:?}");
        }
    }

    #[test]
    fn la_mediana_de_impares_pares_uno_y_ninguno() {
        assert_eq!(mediana(&[]), None);
        assert_eq!(mediana(&[7]), Some(7));
        assert_eq!(mediana(&[30, 10, 20]), Some(20));
        assert_eq!(mediana(&[40, 10, 30, 20]), Some(25));
        assert_eq!(mediana(&[1, 2]), Some(1), "se trunca");
        assert_eq!(mediana(&[u64::MAX, u64::MAX]), Some(u64::MAX), "sin desbordar");
    }

    #[test]
    fn la_respuesta_es_del_evento_al_inicio_del_turno_siguiente() {
        let e = [
            ev("a", "p", Estado::Termino, t("2026-11-30T10:00:00Z"), Some(t("2026-11-30T09:50:00Z"))),
            ev("a", "p", Estado::Termino, t("2026-11-30T10:30:00Z"), Some(t("2026-11-30T10:05:00Z"))),
            ev("a", "p", Estado::Pregunta, t("2026-11-30T11:00:00Z"), Some(t("2026-11-30T10:40:00Z"))),
        ];
        assert_eq!(respuestas(&e), vec![(0, 300), (1, 600)]);
    }

    #[test]
    fn sin_evento_posterior_o_en_la_misma_tanda_no_hay_respuesta() {
        // Un único evento: nadie volvió todavía.
        assert!(respuestas(&[ev("a", "p", Estado::Termino, 1_000_000, Some(500_000))]).is_empty());
        // El Stop siguiente empezó antes que el evento: es el mismo turno.
        let mismo = [ev("a", "p", Estado::Pregunta, 2_000_000, Some(1_000_000)), ev("a", "p", Estado::Termino, 3_000_000, Some(1_000_000))];
        assert!(respuestas(&mismo).is_empty());
        // Empate exacto: no es una respuesta.
        let empate = [ev("a", "p", Estado::Termino, 2_000_000, None), ev("a", "p", Estado::Termino, 3_000_000, Some(2_000_000))];
        assert!(respuestas(&empate).is_empty());
    }

    #[test]
    fn un_permiso_en_el_medio_se_saltea_y_un_permiso_no_espera_respuesta() {
        let e = [
            ev("a", "p", Estado::Termino, 1_000_000, Some(100_000)),
            ev("a", "p", Estado::Permiso, 1_900_000, None),
            ev("a", "p", Estado::Termino, 2_500_000, Some(1_500_000)),
        ];
        assert_eq!(respuestas(&e), vec![(0, 500)]);
    }

    #[test]
    fn sin_inicio_conocido_no_se_adivina() {
        let e = [ev("a", "p", Estado::Termino, 1_000_000, None), ev("a", "p", Estado::Termino, 2_000_000, None)];
        assert!(respuestas(&e).is_empty());
        // Una pregunta de notificación (sin inicio) en el medio corta la cadena en vez de inventar.
        let medio = [
            ev("a", "p", Estado::Termino, 1_000_000, Some(100_000)),
            ev("a", "p", Estado::Pregunta, 1_500_000, None),
            ev("a", "p", Estado::Termino, 2_000_000, Some(1_800_000)),
        ];
        assert!(respuestas(&medio).iter().all(|(i, _)| *i != 0));
    }

    #[test]
    fn las_respuestas_absurdas_se_ignoran() {
        let dia = 86_400_000;
        let e = [
            ev("a", "p", Estado::Termino, 1_000_000_000, Some(1)),
            ev("a", "p", Estado::Termino, 1_000_000_000 + dia * 2, Some(1_000_000_000 + dia + 1)), // 24 h y 1 ms: hay 86400 s justos
        ];
        assert_eq!(respuestas(&e), vec![(0, 86_400)], "24 h justas valen");
        let largo = [
            ev("a", "p", Estado::Termino, 1_000_000_000, Some(1)),
            ev("a", "p", Estado::Termino, 1_000_000_000 + dia * 3, Some(1_000_000_000 + dia + 1_000)),
        ];
        assert!(respuestas(&largo).is_empty(), "más de 24 h");
    }

    #[test]
    fn las_sesiones_intercaladas_no_se_mezclan_aunque_el_registro_llegue_desordenado() {
        let e = [
            ev("b", "q", Estado::Termino, 1_100_000, Some(1_000)),
            ev("a", "p", Estado::Termino, 1_000_000, Some(1_000)),
            ev("b", "q", Estado::Termino, 1_900_000, Some(1_400_000)),
            ev("a", "p", Estado::Termino, 1_800_000, Some(1_200_000)),
        ];
        let mut r = respuestas(&e);
        r.sort_unstable();
        assert_eq!(r, vec![(0, 300), (1, 200)]);
    }

    #[test]
    fn la_ventana_arranca_a_la_medianoche_local() {
        // 2026-11-30T02:00Z con UTC-3 es el 29 a las 23:00 locales.
        let ahora = t("2026-11-30T02:00:00Z");
        assert_eq!(inicio_de_ventana(ahora, -180, 1), t("2026-11-29T03:00:00Z"));
        assert_eq!(inicio_de_ventana(ahora, -180, 7), t("2026-11-23T03:00:00Z"));
        // Con UTC+2 el mismo instante ya es el 30 a las 04:00.
        assert_eq!(inicio_de_ventana(ahora, 120, 1), t("2026-11-29T22:00:00Z"));
        // Justo en la medianoche local empieza el día nuevo.
        assert_eq!(inicio_de_ventana(t("2026-11-30T03:00:00Z"), -180, 1), t("2026-11-30T03:00:00Z"));
        assert_eq!(inicio_de_ventana(t("2026-11-30T02:59:59Z"), -180, 1), t("2026-11-29T03:00:00Z"));
    }

    #[test]
    fn resumir_agrupa_por_proyecto_y_cuenta_solo_turnos_de_la_ventana() {
        let desde = t("2026-11-30T00:00:00Z");
        let e = [
            ev("a", "viejo", Estado::Termino, desde - 1, Some(desde - 100)),
            ev("a", "ordenes", Estado::Termino, t("2026-11-30T10:00:00Z"), Some(t("2026-11-30T09:00:00Z"))),
            ev("a", "ordenes", Estado::Permiso, t("2026-11-30T10:20:00Z"), None),
            ev("a", "ordenes", Estado::Termino, t("2026-11-30T10:30:00Z"), Some(t("2026-11-30T10:10:00Z"))),
            ev("b", "tienda", Estado::Pregunta, t("2026-11-30T11:00:00Z"), Some(t("2026-11-30T10:50:00Z"))),
            ev("b", "tienda", Estado::Termino, t("2026-11-30T11:10:00Z"), Some(t("2026-11-30T11:05:00Z"))),
        ];
        let filas = resumir(&e, desde);
        assert_eq!(filas.len(), 2);
        assert_eq!((filas[0].proyecto.as_str(), filas[0].turnos, filas[0].esperas.clone()), ("ordenes", 2, vec![600]));
        assert_eq!((filas[1].proyecto.as_str(), filas[1].turnos, filas[1].esperas.clone()), ("tienda", 2, vec![300]));
    }

    #[test]
    fn una_sesion_que_cruza_la_medianoche_cuenta_en_el_dia_del_evento() {
        let medianoche = t("2026-11-30T00:00:00Z");
        let e = [
            ev("a", "p", Estado::Termino, t("2026-11-29T23:50:00Z"), Some(t("2026-11-29T23:00:00Z"))),
            ev("a", "p", Estado::Termino, t("2026-11-30T00:40:00Z"), Some(t("2026-11-30T00:10:00Z"))),
        ];
        // Hoy: solo cuenta el turno de las 00:40, sin la espera que abrió el de ayer.
        let hoy = resumir(&e, medianoche);
        assert_eq!((hoy[0].turnos, hoy[0].esperas.clone()), (1, vec![]));
        // Ventana de 2 días: los dos turnos y la espera de 20 minutos.
        let dos = resumir(&e, medianoche - DIA_MS);
        assert_eq!((dos[0].turnos, dos[0].esperas.clone()), (2, vec![1200]));
    }

    #[test]
    fn resumir_un_registro_vacio_o_sin_nada_en_la_ventana_no_da_filas() {
        assert!(resumir(&[], 0).is_empty());
        assert!(resumir(&[ev("a", "p", Estado::Termino, 10, None)], 1_000).is_empty());
    }

    #[test]
    fn los_permisos_solos_no_son_turnos() {
        assert!(resumir(&[ev("a", "p", Estado::Permiso, 10, None)], 0).is_empty());
    }

    fn fila(p: &str, turnos: usize, esperas: &[u64]) -> Fila {
        Fila { proyecto: p.into(), turnos, esperas: esperas.to_vec() }
    }

    #[test]
    fn mostrar_alinea_las_columnas_y_suma_el_total() {
        let filas = [fila("ordenes", 12, &[300, 600, 3600]), fila("api", 3, &[45])];
        let salida = mostrar(&filas, 1);
        let lineas: Vec<&str> = salida.lines().collect();
        assert_eq!(lineas[0], "Hoy");
        assert_eq!(lineas[1], "Proyecto  Turnos  Esperó por vos  Mediana");
        assert_eq!(lineas[2], "ordenes       12  1h 15m          10m 00s");
        assert_eq!(lineas[3], "api            3  45s             45s");
        assert_eq!(lineas[4], "Total         15  1h 15m          7m 30s");
        // Todas las columnas arrancan en el mismo lugar.
        let col = |l: &str| l.chars().count();
        assert_eq!(col(lineas[2]).max(col(lineas[3])), col(lineas[2]).max(col(lineas[4])));
    }

    #[test]
    fn mostrar_sin_respuestas_pone_guion_y_los_titulos_dependen_de_los_dias() {
        let salida = mostrar(&[fila("api", 2, &[])], 7);
        let lineas: Vec<&str> = salida.lines().collect();
        assert_eq!(lineas[0], "Últimos 7 días");
        assert_eq!(lineas[2], "api            2  -               -");
        assert!(mostrar(&[fila("api", 1, &[])], 2).starts_with("Últimos 2 días"));
    }

    #[test]
    fn mostrar_sin_filas_avisa_que_no_hay_registros() {
        assert_eq!(mostrar(&[], 1), "Sin registros de hoy.\n");
        assert_eq!(mostrar(&[], 7), "Sin registros de los últimos 7 días.\n");
    }
}

#[cfg(test)]
#[path = "resumen_espera_tests.rs"]
mod espera_tests;
