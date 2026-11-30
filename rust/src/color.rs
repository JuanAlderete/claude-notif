//! Colores de la tarjeta a partir del énfasis de Windows.

use crate::aviso::Resultado;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

pub const GRIS_TARJETA: Rgb = Rgb(0x2A, 0x2A, 0x2E);
pub const TEXTO: Rgb = Rgb(0xF5, 0xF5, 0xF7);
const TEXTO_SECUNDARIO: Rgb = Rgb(0xEB, 0xEB, 0xF5);
pub const INTENSIDAD_ESPERA: f64 = 0.30;

/// Pares (claro, oscuro) del degradé de las iniciales.
pub const MONOGRAMAS: [(Rgb, Rgb); 8] = [
    (Rgb(0xFF, 0x9F, 0x6E), Rgb(0xF0, 0x6A, 0x3A)),
    (Rgb(0x6F, 0xE3, 0xD5), Rgb(0x2F, 0xB3, 0xA5)),
    (Rgb(0x94, 0xC1, 0xFF), Rgb(0x4F, 0x86, 0xF0)),
    (Rgb(0x8E, 0xE0, 0x7A), Rgb(0x3F, 0xAE, 0x4A)),
    (Rgb(0xFF, 0xD3, 0x6E), Rgb(0xE9, 0xA9, 0x20)),
    (Rgb(0xFF, 0x8A, 0x8A), Rgb(0xE5, 0x48, 0x4D)),
    (Rgb(0x7D, 0xD3, 0xFC), Rgb(0x0E, 0xA5, 0xE9)),
    (Rgb(0xF9, 0xA8, 0xD4), Rgb(0xDB, 0x27, 0x77)),
];

pub fn mezclar(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let m = |x: u8, y: u8| (x as f64 * t + y as f64 * (1.0 - t)).round() as u8;
    Rgb(m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

fn luminancia(c: Rgb) -> f64 {
    let canal = |v: u8| {
        let v = v as f64 / 255.0;
        if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * canal(c.0) + 0.7152 * canal(c.1) + 0.0722 * canal(c.2)
}

pub fn contraste(a: Rgb, b: Rgb) -> f64 {
    let (x, y) = (luminancia(a), luminancia(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// Fondo de una tarjeta que te espera: el énfasis mezclado con el gris de la tarjeta.
/// El texto va siempre claro; con énfasis muy claros (blanco, amarillo) baja la intensidad hasta que se lea (AA).
pub fn fondo_espera(enfasis: Rgb) -> Rgb {
    let mut t = INTENSIDAD_ESPERA;
    loop {
        let fondo = mezclar(enfasis, GRIS_TARJETA, t);
        if t <= 0.0 || contraste(texto_secundario(fondo), fondo) >= 4.5 {
            return fondo;
        }
        t -= 0.02;
    }
}

pub fn texto_secundario(fondo: Rgb) -> Rgb {
    mezclar(TEXTO_SECUNDARIO, fondo, 0.80)
}

/// Color del punto de resultado: verde ok, ámbar pregunta, rojo fallo.
pub fn resultado(r: Resultado) -> Rgb {
    match r {
        Resultado::Ok => Rgb(0x3C, 0xD0, 0x70),
        Resultado::Pregunta => Rgb(0xFF, 0xC8, 0x3D),
        Resultado::Fallo => Rgb(0xFF, 0x5C, 0x5C),
    }
}

pub fn tono(c: Rgb) -> Option<f64> {
    let (r, g, b) = (c.0 as f64 / 255.0, c.1 as f64 / 255.0, c.2 as f64 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    if d == 0.0 {
        return None;
    }
    let h = if max == r { ((g - b) / d).rem_euclid(6.0) } else if max == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
    Some((h * 60.0).rem_euclid(360.0))
}

/// Índice de MONOGRAMAS para el proyecto: fijo por nombre y lejos del tono del énfasis.
pub fn monograma(proyecto: &str, enfasis: Rgb) -> usize {
    let hash = proyecto.chars().fold(0u64, |h, c| (h * 31 + c as u64) % 1_000_003) as usize;
    let tono_enfasis = tono(enfasis);
    (0..MONOGRAMAS.len())
        .map(|i| (hash + i) % MONOGRAMAS.len())
        .find(|&i| match (tono_enfasis, tono(MONOGRAMAS[i].0)) {
            (Some(te), Some(tm)) => {
                let d = (te - tm).abs();
                d.min(360.0 - d) >= 35.0
            }
            _ => true,
        })
        .unwrap_or(hash % MONOGRAMAS.len())
}

// Modos de falla:
// - Borde: t = 0 y t = 1 en la mezcla; énfasis gris (sin tono); énfasis blanco o negro.
// - Duplicado: el mismo proyecto siempre da el mismo monograma.
// - Choque: un monograma del mismo tono que el énfasis se saltea.
// - Contraste: el texto pasa AA (4,5:1) sobre cualquier fondo de espera.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cada_resultado_tiene_su_color_y_se_ve_sobre_la_tarjeta() {
        let [ok, pregunta, fallo] = [Resultado::Ok, Resultado::Pregunta, Resultado::Fallo].map(resultado);
        assert!(ok != pregunta && pregunta != fallo && ok != fallo);
        assert!(ok.1 > ok.0 && ok.1 > ok.2, "el ok es verde");
        assert!(fallo.0 > fallo.1 && fallo.0 > fallo.2, "el fallo es rojo");
        assert!(pregunta.0 > pregunta.2 && pregunta.1 > pregunta.2, "la pregunta es ámbar");
        for c in [ok, pregunta, fallo] {
            assert!(contraste(c, GRIS_TARJETA) >= 3.0, "{c:?}");
        }
    }

    #[test]
    fn mezcla_en_los_extremos_y_al_30() {
        let a = Rgb(0xF3, 0x80, 0x64);
        assert_eq!(mezclar(a, GRIS_TARJETA, 1.0), a);
        assert_eq!(mezclar(a, GRIS_TARJETA, 0.0), GRIS_TARJETA);
        assert_eq!(fondo_espera(a), Rgb(0x66, 0x44, 0x3E));
    }

    #[test]
    fn un_enfasis_muy_claro_baja_la_intensidad_pero_sigue_tenido() {
        let f = fondo_espera(Rgb(255, 255, 255));
        assert_ne!(f, GRIS_TARJETA);
        assert_ne!(f, mezclar(Rgb(255, 255, 255), GRIS_TARJETA, INTENSIDAD_ESPERA));
    }

    #[test]
    fn contraste_conocido() {
        assert!((contraste(Rgb(0, 0, 0), Rgb(255, 255, 255)) - 21.0).abs() < 0.01);
        assert!((contraste(TEXTO, Rgb(0x66, 0x44, 0x3E)) - 7.8).abs() < 0.1);
    }

    #[test]
    fn el_texto_pasa_aa_sobre_cualquier_enfasis() {
        for enfasis in [Rgb(0xF3, 0x80, 0x64), Rgb(255, 255, 255), Rgb(0, 0, 0), Rgb(0x60, 0xCD, 0xFF), Rgb(255, 255, 0), Rgb(0, 0x78, 0xD4)] {
            let f = fondo_espera(enfasis);
            assert!(contraste(TEXTO, f) >= 4.5, "{enfasis:?}");
            assert!(contraste(texto_secundario(f), f) >= 4.5, "{enfasis:?} secundario");
        }
    }

    #[test]
    fn tono_de_colores_puros_y_gris() {
        assert_eq!(tono(Rgb(255, 0, 0)), Some(0.0));
        assert!((tono(Rgb(0, 0, 255)).unwrap() - 240.0).abs() < 0.01);
        assert_eq!(tono(Rgb(128, 128, 128)), None);
    }

    #[test]
    fn monograma_fijo_por_proyecto() {
        let e = Rgb(128, 128, 128);
        assert_eq!(monograma("ordenes", e), monograma("ordenes", e));
        assert!(monograma("ordenes", e) < MONOGRAMAS.len());
        let distintos: std::collections::HashSet<_> = ["a", "b", "c", "d", "e", "f", "g", "h"].iter().map(|p| monograma(p, e)).collect();
        assert!(distintos.len() > 1);
    }

    #[test]
    fn monograma_evita_el_tono_del_enfasis() {
        let gris = Rgb(128, 128, 128);
        for p in ["ordenes", "agenda", "panel-clientes", "x"] {
            let sin_choque = monograma(p, gris);
            let enfasis_igual = MONOGRAMAS[sin_choque].0;
            let elegido = monograma(p, enfasis_igual);
            assert_ne!(elegido, sin_choque, "{p}");
            let d = (tono(MONOGRAMAS[elegido].0).unwrap() - tono(enfasis_igual).unwrap()).abs();
            assert!(d.min(360.0 - d) >= 35.0, "{p}");
        }
    }
}
