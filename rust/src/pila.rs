//! Posiciones de las tarjetas: pila pegada abajo, la más nueva arriba (índice 0).

/// Devuelve la coordenada superior de cada tarjeta. `fondo` es el borde inferior de la última.
pub fn posiciones(altos: &[f32], fondo: f32, separacion: f32) -> Vec<f32> {
    let mut tops = vec![0.0; altos.len()];
    let mut borde = fondo;
    for (i, alto) in altos.iter().enumerate().rev() {
        tops[i] = borde - alto;
        borde = tops[i] - separacion;
    }
    tops
}

// Modos de falla: vacío (sin tarjetas), una sola, varias con altos distintos.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sin_tarjetas_no_hay_posiciones() {
        assert!(posiciones(&[], 700.0, 8.0).is_empty());
    }

    #[test]
    fn una_tarjeta_queda_apoyada_en_el_fondo() {
        assert_eq!(posiciones(&[100.0], 700.0, 8.0), vec![600.0]);
    }

    #[test]
    fn varias_se_apilan_hacia_arriba_con_separacion() {
        assert_eq!(posiciones(&[80.0, 100.0, 50.0], 700.0, 8.0), vec![454.0, 542.0, 650.0]);
    }
}
