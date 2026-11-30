//! Arranque del popup: instancia única sin perder el aviso con el que lo lanzaron.

pub const REINTENTOS: usize = 30;
pub const ESPERA_MS: u64 = 50;

#[derive(Debug, PartialEq, Eq)]
pub enum Arranque {
    /// Este proceso es el popup.
    SerPopup,
    /// Había otro popup y confirmó el aviso: este proceso termina.
    Reenviado,
    Fallo,
}

/// Popup recién lanzado: toma el control si no hay otro; si lo hay, le pasa el aviso. Si el otro se está cerrando
/// (no confirma), reintenta hasta poder tomar el control: el aviso nunca queda en el aire.
pub fn arrancar(tomar_control: &dyn Fn() -> bool, enviar: &dyn Fn() -> bool, esperar: &dyn Fn(u64)) -> Arranque {
    for intento in 0..=REINTENTOS {
        if intento > 0 {
            esperar(ESPERA_MS);
        }
        if tomar_control() {
            return Arranque::SerPopup;
        }
        if enviar() {
            return Arranque::Reenviado;
        }
    }
    Arranque::Fallo
}

// Modos de falla:
// - Sin otro popup: toma el control sin enviar.
// - Otro popup que confirma: reenvía y termina.
// - Otro popup cerrándose (no confirma): espera y toma su lugar.
// - Nada se resuelve: Fallo tras REINTENTOS, con esperas acotadas.
#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn sin_otro_popup_toma_el_control_sin_enviar() {
        let envios = Cell::new(0);
        assert_eq!(arrancar(&|| true, &|| { envios.set(envios.get() + 1); true }, &|_| {}), Arranque::SerPopup);
        assert_eq!(envios.get(), 0);
    }

    #[test]
    fn con_otro_popup_que_confirma_reenvia() {
        assert_eq!(arrancar(&|| false, &|| true, &|_| {}), Arranque::Reenviado);
    }

    #[test]
    fn si_el_otro_se_esta_cerrando_espera_y_toma_el_control() {
        let intentos = Cell::new(0);
        let tomar = || { intentos.set(intentos.get() + 1); intentos.get() >= 3 };
        let esperado = Cell::new(0u64);
        assert_eq!(arrancar(&tomar, &|| false, &|ms| esperado.set(esperado.get() + ms)), Arranque::SerPopup);
        assert_eq!((intentos.get(), esperado.get()), (3, 2 * ESPERA_MS));
    }

    #[test]
    fn si_nunca_se_resuelve_falla_tras_los_reintentos() {
        let intentos = Cell::new(0);
        let esperado = Cell::new(0u64);
        assert_eq!(arrancar(&|| { intentos.set(intentos.get() + 1); false }, &|| false, &|ms| esperado.set(esperado.get() + ms)), Arranque::Fallo);
        assert_eq!((intentos.get(), esperado.get()), (1 + REINTENTOS, REINTENTOS as u64 * ESPERA_MS));
    }
}
