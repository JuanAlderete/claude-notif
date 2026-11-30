//! Curvas de animación y su muestreo en tramos para DirectComposition.

/// Desaceleración larga, estilo macOS (entradas).
pub fn quintica_salida(t: f64) -> f64 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(5)
}

/// Aceleración (salidas).
pub fn cubica_entrada(t: f64) -> f64 {
    t.clamp(0.0, 1.0).powi(3)
}

/// `n` tramos de `desde` a `hasta` siguiendo `curva`: n+1 valores, extremos exactos.
pub fn muestras(desde: f64, hasta: f64, n: usize, curva: fn(f64) -> f64) -> Vec<f64> {
    (0..=n)
        .map(|i| match i {
            0 => desde,
            i if i == n => hasta,
            i => desde + (hasta - desde) * curva(i as f64 / n as f64),
        })
        .collect()
}

// Modos de falla: extremos (0 y 1), monotonía, n = 1, t fuera de [0, 1].
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curvas_en_puntos_conocidos() {
        assert_eq!(quintica_salida(0.0), 0.0);
        assert_eq!(quintica_salida(1.0), 1.0);
        assert!((quintica_salida(0.5) - 0.96875).abs() < 1e-9);
        assert!((cubica_entrada(0.5) - 0.125).abs() < 1e-9);
    }

    #[test]
    fn curvas_recortan_fuera_de_rango() {
        assert_eq!(quintica_salida(-1.0), 0.0);
        assert_eq!(cubica_entrada(2.0), 1.0);
    }

    #[test]
    fn muestras_con_extremos_exactos_y_monotonas() {
        let m = muestras(420.0, 0.0, 24, quintica_salida);
        assert_eq!(m.len(), 25);
        assert_eq!((m[0], m[24]), (420.0, 0.0));
        assert!(m.windows(2).all(|w| w[1] <= w[0]));
    }

    #[test]
    fn un_tramo_son_dos_valores() {
        assert_eq!(muestras(0.0, 10.0, 1, cubica_entrada), vec![0.0, 10.0]);
    }
}
