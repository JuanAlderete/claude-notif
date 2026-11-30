//! Geometría de los botones Permitir / Rechazar de una tarjeta de permiso (DIP, origen en la esquina de la tarjeta).

use crate::permiso::Decision;

/// Lo que se lee en lugar de Permitir cuando la acción no se ve entera.
pub const AVISO_NO_COMPLETA: &str = "No se ve completa: respondé en el chat";
pub const ALTO: f32 = 28.0;
pub const ANCHO: f32 = 104.0;
/// Donde empieza el primer botón: alineado con el texto de la tarjeta.
pub const X: f32 = 61.0;
const SEPARACION: f32 = 8.0;
const AIRE_ARRIBA: f32 = 10.0;
const AIRE_ABAJO: f32 = 13.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Boton {
    Permitir,
    Rechazar,
}

impl Boton {
    pub const AMBOS: [Boton; 2] = [Boton::Permitir, Boton::Rechazar];

    pub fn texto(self) -> &'static str {
        match self {
            Boton::Permitir => "Permitir",
            Boton::Rechazar => "Rechazar",
        }
    }

    pub fn decision(self) -> Decision {
        match self {
            Boton::Permitir => Decision::Permitir,
            Boton::Rechazar => Decision::Rechazar,
        }
    }

    /// Izquierda del botón.
    pub fn x(self) -> f32 {
        match self {
            Boton::Permitir => X,
            Boton::Rechazar => X + ANCHO + SEPARACION,
        }
    }
}

/// Cuánto después de aparecer entera la tarjeta empiezan a valer los clics en los botones.
pub const ARMADO_MS: u64 = 600;

/// ¿Ya valen los clics en Permitir y Rechazar? Evita aprobar de un clic que iba para otra ventana. El reloj se inyecta.
pub fn armado(ahora_ms: u64, aparecio_ms: u64) -> bool {
    ahora_ms >= aparecio_ms.saturating_add(ARMADO_MS)
}

/// Alto de la tarjeta una vez que se le suman los botones debajo del texto (que termina en `y_fin_texto`).
pub fn alto_con_botones(y_fin_texto: f32) -> f32 {
    y_fin_texto + AIRE_ARRIBA + ALTO + AIRE_ABAJO
}

/// Arriba de la fila de botones en una tarjeta de ese alto.
pub fn y_fila(alto: f32) -> f32 {
    alto - AIRE_ABAJO - ALTO
}

/// El botón bajo el punto (x, y), en coordenadas de la tarjeta. Sin `permitir`, ese botón no existe. Los bordes izquierdo y superior cuentan; el derecho y el inferior no.
pub fn boton_en(x: f32, y: f32, alto: f32, permitir: bool) -> Option<Boton> {
    let arriba = y_fila(alto);
    if y < arriba || y >= arriba + ALTO {
        return None;
    }
    Boton::AMBOS.into_iter().filter(|b| permitir || *b != Boton::Permitir).find(|b| x >= b.x() && x < b.x() + ANCHO)
}

// Modos de falla:
// - Fuera de la fila (arriba, abajo), de los botones (a la izquierda, en la separación, a la derecha) -> None.
// - Armado: antes de 600 ms desde que la tarjeta terminó de entrar no valen los clics; reloj atrasado -> no armado.
// - Bordes: el primer píxel de cada botón cuenta; el que sigue al último, no.
#[cfg(test)]
mod tests {
    use super::*;

    const ALTO_TARJETA: f32 = 120.0;

    #[test]
    fn los_botones_caben_dentro_de_la_tarjeta_y_no_se_pisan() {
        assert!(Boton::Permitir.x() + ANCHO < Boton::Rechazar.x());
        assert!(Boton::Rechazar.x() + ANCHO <= 356.0 - 14.0);
    }

    #[test]
    fn la_fila_queda_dentro_del_alto_calculado() {
        let alto = alto_con_botones(70.0);
        assert_eq!(alto, 70.0 + 10.0 + 28.0 + 13.0);
        assert_eq!(y_fila(alto), 80.0);
        assert_eq!(y_fila(alto) + ALTO + 13.0, alto);
        assert_eq!(alto_con_botones(0.0), 51.0);
    }

    #[test]
    fn acierta_cada_boton_con_dos_puntos_distintos() {
        let y = y_fila(ALTO_TARJETA) + 5.0;
        assert_eq!(boton_en(70.0, y, ALTO_TARJETA, true), Some(Boton::Permitir));
        assert_eq!(boton_en(150.0, y, ALTO_TARJETA, true), Some(Boton::Permitir));
        assert_eq!(boton_en(180.0, y, ALTO_TARJETA, true), Some(Boton::Rechazar));
        assert_eq!(boton_en(260.0, y + 10.0, ALTO_TARJETA, true), Some(Boton::Rechazar));
    }

    #[test]
    fn el_hueco_el_costado_y_otras_alturas_no_son_botones() {
        let y = y_fila(ALTO_TARJETA) + 5.0;
        let hueco = X + ANCHO + SEPARACION / 2.0;
        assert_eq!(boton_en(hueco, y, ALTO_TARJETA, true), None);
        assert_eq!(boton_en(X - 1.0, y, ALTO_TARJETA, true), None);
        assert_eq!(boton_en(Boton::Rechazar.x() + ANCHO + 1.0, y, ALTO_TARJETA, true), None);
        assert_eq!(boton_en(70.0, y_fila(ALTO_TARJETA) - 1.0, ALTO_TARJETA, true), None);
        assert_eq!(boton_en(70.0, 10.0, ALTO_TARJETA, true), None);
        assert_eq!(boton_en(70.0, ALTO_TARJETA, ALTO_TARJETA, true), None);
        assert_eq!(boton_en(-5.0, -5.0, ALTO_TARJETA, true), None);
    }

    #[test]
    fn los_bordes_cuentan_por_la_izquierda_y_arriba() {
        let arriba = y_fila(ALTO_TARJETA);
        assert_eq!(boton_en(X, arriba, ALTO_TARJETA, true), Some(Boton::Permitir));
        assert_eq!(boton_en(X + ANCHO, arriba, ALTO_TARJETA, true), None);
        assert_eq!(boton_en(X + ANCHO - 0.01, arriba + ALTO - 0.01, ALTO_TARJETA, true), Some(Boton::Permitir));
        assert_eq!(boton_en(X, arriba + ALTO, ALTO_TARJETA, true), None);
        assert_eq!(boton_en(Boton::Rechazar.x(), arriba, ALTO_TARJETA, true), Some(Boton::Rechazar));
    }

    #[test]
    fn sin_permitir_solo_queda_rechazar() {
        let y = y_fila(ALTO_TARJETA) + 5.0;
        assert_eq!(boton_en(70.0, y, ALTO_TARJETA, false), None);
        assert_eq!(boton_en(X, y_fila(ALTO_TARJETA), ALTO_TARJETA, false), None);
        assert_eq!(boton_en(X + ANCHO - 1.0, y, ALTO_TARJETA, false), None);
        assert_eq!(boton_en(180.0, y, ALTO_TARJETA, false), Some(Boton::Rechazar));
        assert_eq!(boton_en(Boton::Rechazar.x(), y, ALTO_TARJETA, false), Some(Boton::Rechazar));
        assert_eq!(boton_en(70.0, y, ALTO_TARJETA, true), Some(Boton::Permitir));
    }

    #[test]
    fn los_clics_no_valen_antes_de_los_600_ms_de_aparecer() {
        assert!(!armado(1_000, 1_000));
        assert!(!armado(1_599, 1_000));
        assert!(armado(1_600, 1_000));
        assert!(armado(9_000, 1_000));
    }

    #[test]
    fn antes_de_aparecer_o_con_reloj_raro_no_esta_armado() {
        assert!(!armado(0, 1_000));
        assert!(!armado(500, 1_000));
        assert!(!armado(u64::MAX - 1, u64::MAX));
        assert!(armado(u64::MAX, u64::MAX - 600));
    }

    #[test]
    fn cada_boton_tiene_su_decision_y_su_texto() {
        assert_eq!((Boton::Permitir.decision(), Boton::Permitir.texto()), (Decision::Permitir, "Permitir"));
        assert_eq!((Boton::Rechazar.decision(), Boton::Rechazar.texto()), (Decision::Rechazar, "Rechazar"));
    }
}
