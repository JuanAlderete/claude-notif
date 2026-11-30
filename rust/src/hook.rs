//! Hook de Claude Code: stdin -> aviso -> popup. Nunca espera al popup: Claude Code no se frena.

use crate::aviso::{Aviso, Contexto, construir_aviso};

#[derive(Debug, PartialEq, Eq)]
pub enum Resultado {
    Enviado,
    Lanzado,
    Invalido,
    Ignorado,
    Error,
}

pub trait Puertos {
    fn guardar_diagnostico(&self, crudo: &str);
    /// Entrega al popup que ya corre. false si no hay ninguno.
    fn enviar(&self, aviso: &Aviso) -> bool;
    /// Lanza un popup nuevo con el aviso de arranque, sin esperarlo.
    fn lanzar_popup(&self, aviso: &Aviso) -> bool;
}

pub fn procesar(crudo: &str, ctx: &Contexto, p: &dyn Puertos) -> Resultado {
    p.guardar_diagnostico(crudo);
    let Ok(entrada) = serde_json::from_str(crudo) else { return Resultado::Invalido };
    let Some(aviso) = construir_aviso(&entrada, ctx) else { return Resultado::Ignorado };
    if p.enviar(&aviso) {
        Resultado::Enviado
    } else if p.lanzar_popup(&aviso) {
        Resultado::Lanzado
    } else {
        Resultado::Error
    }
}

// Modos de falla:
// - Vacío / forma incorrecta: stdin vacío o JSON roto -> Invalido, no envía ni lanza.
// - Ignorado: evento sin aviso -> no envía; igual guarda el diagnóstico.
// - Sin popup: lo lanza UNA vez con el aviso y sale, sin reintentar ni esperar.
// - El lanzamiento falla -> Error.
#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    struct Falso {
        diagnosticos: RefCell<Vec<String>>,
        envios: Cell<usize>,
        popup_vivo: bool,
        lanzados: RefCell<Vec<Aviso>>,
        lanza_ok: bool,
    }

    impl Falso {
        fn nuevo(popup_vivo: bool, lanza_ok: bool) -> Self {
            Falso { diagnosticos: RefCell::new(vec![]), envios: Cell::new(0), popup_vivo, lanzados: RefCell::new(vec![]), lanza_ok }
        }
    }

    impl Puertos for Falso {
        fn guardar_diagnostico(&self, crudo: &str) {
            self.diagnosticos.borrow_mut().push(crudo.into());
        }
        fn enviar(&self, _: &Aviso) -> bool {
            self.envios.set(self.envios.get() + 1);
            self.popup_vivo
        }
        fn lanzar_popup(&self, aviso: &Aviso) -> bool {
            self.lanzados.borrow_mut().push(aviso.clone());
            self.lanza_ok
        }
    }

    fn sin_archivo(_: &str) -> Option<String> {
        None
    }
    fn ctx() -> Contexto<'static> {
        Contexto { entrypoint: Some("claude-vscode"), hora: (11, 42), leer_archivo: &sin_archivo, origen: crate::origen::Origen::Vscode, ahora_ms: 0, min_turno_segundos: 0, permiso_espera_segundos: 300, id_pedido: 1 }
    }
    const STOP: &str = r#"{"hook_event_name":"Stop","session_id":"a-1","cwd":"C:/r/ordenes","last_assistant_message":"Listo."}"#;

    #[test]
    fn con_el_popup_vivo_envia_una_vez_sin_lanzar() {
        let f = Falso::nuevo(true, true);
        assert_eq!(procesar(STOP, &ctx(), &f), Resultado::Enviado);
        assert_eq!((f.envios.get(), f.lanzados.borrow().len()), (1, 0));
        assert_eq!(*f.diagnosticos.borrow(), vec![STOP]);
    }

    #[test]
    fn sin_popup_lo_lanza_con_el_aviso_y_no_reintenta() {
        let f = Falso::nuevo(false, true);
        assert_eq!(procesar(STOP, &ctx(), &f), Resultado::Lanzado);
        assert_eq!(f.envios.get(), 1);
        let lanzados = f.lanzados.borrow();
        assert_eq!(lanzados.len(), 1);
        assert_eq!((lanzados[0].proyecto.as_str(), lanzados[0].sesion.as_str()), ("ordenes", "a-1"));
    }

    #[test]
    fn si_el_lanzamiento_falla_es_error() {
        let f = Falso::nuevo(false, false);
        assert_eq!(procesar(STOP, &ctx(), &f), Resultado::Error);
        assert_eq!(f.lanzados.borrow().len(), 1);
    }

    #[test]
    fn entrada_rota_o_vacia_no_envia() {
        for crudo in ["", "{no"] {
            let f = Falso::nuevo(true, true);
            assert_eq!(procesar(crudo, &ctx(), &f), Resultado::Invalido);
            assert_eq!((f.envios.get(), f.lanzados.borrow().len()), (0, 0));
        }
    }

    #[test]
    fn evento_ignorado_no_envia_pero_queda_el_diagnostico() {
        let f = Falso::nuevo(true, true);
        let crudo = r#"{"hook_event_name":"Notification","notification_type":"idle_prompt","cwd":"C:/r/a"}"#;
        assert_eq!(procesar(crudo, &ctx(), &f), Resultado::Ignorado);
        assert_eq!(f.envios.get(), 0);
        assert_eq!(f.diagnosticos.borrow().len(), 1);
    }

    #[test]
    fn un_turno_corto_no_envia_ni_lanza_pero_uno_largo_si() {
        let pedido = r#"{"type":"user","timestamp":"2026-11-30T14:03:12Z","message":{"content":"hacé esto"}}"#;
        let leer = |_: &str| Some(pedido.to_string());
        let t0 = 1_796_047_392_000;
        let con_ahora = |ahora_ms| Contexto { ahora_ms, min_turno_segundos: 30, leer_archivo: &leer, ..ctx() };
        let crudo = r#"{"hook_event_name":"Stop","session_id":"a-1","cwd":"C:/r/ordenes","last_assistant_message":"Listo.","transcript_path":"t.jsonl"}"#;

        let corto = Falso::nuevo(true, true);
        assert_eq!(procesar(crudo, &con_ahora(t0 + 5_000), &corto), Resultado::Ignorado);
        assert_eq!((corto.envios.get(), corto.lanzados.borrow().len()), (0, 0));

        let largo = Falso::nuevo(true, true);
        assert_eq!(procesar(crudo, &con_ahora(t0 + 252_000), &largo), Resultado::Enviado);
    }
}
