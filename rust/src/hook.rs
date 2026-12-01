//! Hook de Claude Code: stdin -> aviso -> popup. Nunca espera al popup, salvo un PermissionRequest con botones:
//! ese espera la decisión de la tarjeta (con tope) y, ante cualquier problema, no decide nada.

use crate::aviso::{Agente, Aviso, Contexto, construir};
use crate::permiso::{Decision, Pedido, Plazo};
use crate::registro::{Evento, evento_de};

#[derive(Debug, PartialEq, Eq)]
pub enum Resultado {
    Enviado,
    Lanzado,
    Invalido,
    Ignorado,
    Error,
    /// PermissionRequest con botones: lo que hay que contestarle a Claude Code.
    Decidido(Decision),
    /// Lo mismo para un permiso de opencode: se contesta con otro formato.
    DecididoOpencode(Decision),
}

pub trait Puertos {
    fn guardar_diagnostico(&self, crudo: &str);
    /// Entrega al popup que ya corre. false si no hay ninguno.
    fn enviar(&self, aviso: &Aviso) -> bool;
    /// Lanza un popup nuevo con el aviso de arranque, sin esperarlo.
    fn lanzar_popup(&self, aviso: &Aviso) -> bool;
    /// Entrega el aviso al popup que ya corre y espera la decisión (hasta el tope del pedido).
    /// None si no hay popup; Some(SinDecision) si lo recibió pero no hubo respuesta (tiempo, cierre, error).
    /// `restante_ms` es lo que queda del tope total del hook: la espera de la decisión no lo pasa.
    fn pedir(&self, aviso: &Aviso, pedido: &Pedido, restante_ms: u64) -> Option<Decision>;
    /// Tras lanzar el popup: se engancha al pedido que ya está en su tarjeta y espera la decisión, sin pasar del plazo
    /// (los reintentos de enganche descuentan del mismo plazo).
    fn esperar_pedido(&self, pedido: &Pedido, plazo: &Plazo) -> Decision;
    /// Reloj monótono en milisegundos, para medir el tope total del hook.
    fn ahora_ms(&self) -> u64;
    /// Anota el evento en el registro diario. Nunca falla hacia afuera: un error se diagnostica y el hook sigue.
    fn registrar(&self, evento: &Evento);
}

pub fn procesar(crudo: &str, ctx: &Contexto, p: &dyn Puertos) -> Resultado {
    let inicio_ms = p.ahora_ms();
    p.guardar_diagnostico(crudo);
    let Ok(entrada) = serde_json::from_str(crudo) else { return Resultado::Invalido };
    let Some(construido) = construir(&entrada, ctx) else { return Resultado::Ignorado };
    // Se anota antes de entregar o esperar: un permiso bloqueado también queda en el registro.
    p.registrar(&evento_de(&construido, ctx.ahora_ms));
    if construido.suprimido {
        return Resultado::Ignorado;
    }
    let aviso = construido.aviso;
    if let Some(pedido) = aviso.pedido.filter(|p| p.botones) {
        let decision = decidir(&aviso, &pedido, p, inicio_ms);
        return match aviso.agente {
            Agente::Opencode => Resultado::DecididoOpencode(decision),
            Agente::ClaudeCode => Resultado::Decidido(decision),
        };
    }
    if p.enviar(&aviso) {
        Resultado::Enviado
    } else if p.lanzar_popup(&aviso) {
        Resultado::Lanzado
    } else {
        Resultado::Error
    }
}

fn decidir(aviso: &Aviso, pedido: &Pedido, p: &dyn Puertos, inicio_ms: u64) -> Decision {
    let plazo = Plazo::desde(inicio_ms, pedido.espera_segundos);
    match p.pedir(aviso, pedido, plazo.restante_ms(p.ahora_ms())) {
        Some(d) => d,
        None if p.lanzar_popup(aviso) && plazo.restante_ms(p.ahora_ms()) > 0 => p.esperar_pedido(pedido, &plazo),
        None => Decision::SinDecision,
    }
}

// Modos de falla:
// - Vacío / forma incorrecta: stdin vacío o JSON roto -> Invalido, no envía ni lanza.
// - Ignorado: evento sin aviso -> no envía; igual guarda el diagnóstico.
// - Sin popup: lo lanza UNA vez con el aviso y sale, sin reintentar ni esperar.
// - El lanzamiento falla -> Error.
// - Un solo tope desde que arranca el hook: pedir, lanzar el popup y los reintentos de enganche descuentan del mismo plazo;
//   si lanzar se come todo el plazo, no espera más.
// - PermissionRequest con botones: popup vivo -> espera su decisión; sin popup -> lo lanza y se engancha; sin popup y
//   sin poder lanzarlo, sin respuesta, con respuesta rota o vencida -> SinDecision (el diálogo normal de Claude Code).
// - PermissionRequest sin botones (preguntas, planes, espera 0) y el resto de los eventos: no esperan nada.
// - Registro: todo evento que avisa (o avisaría) se anota ANTES de entregarse o esperar; un turno corto suprimido también;
//   entrada rota o evento ignorado, no. Anotar nunca frena ni cambia lo que sigue.
// - Notification permission_prompt (instalaciones sin el hook nuevo): avisa sin pedido ni botones y no espera.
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
        /// Lo que contesta el popup vivo a un pedido.
        respuesta: Decision,
        pedidos: RefCell<Vec<(Aviso, Pedido)>>,
        esperados: RefCell<Vec<(Pedido, u64)>>,
        /// Reloj falso, en ms; lanzar el popup lo adelanta `tarda_en_lanzar_ms`.
        reloj: Cell<u64>,
        tarda_en_lanzar_ms: u64,
        /// Los `restante_ms` con que se pidió la decisión.
        restantes: RefCell<Vec<u64>>,
        /// Lo que contesta el popup recién lanzado.
        respuesta_tras_lanzar: Decision,
        /// Lo que se anotó en el registro, y cuántos envíos / pedidos había hasta ese momento.
        registrados: RefCell<Vec<Evento>>,
        orden: RefCell<Vec<&'static str>>,
    }

    impl Falso {
        fn nuevo(popup_vivo: bool, lanza_ok: bool) -> Self {
            Falso {
                diagnosticos: RefCell::new(vec![]),
                envios: Cell::new(0),
                popup_vivo,
                lanzados: RefCell::new(vec![]),
                lanza_ok,
                respuesta: Decision::SinDecision,
                pedidos: RefCell::new(vec![]),
                esperados: RefCell::new(vec![]),
                reloj: Cell::new(500),
                tarda_en_lanzar_ms: 0,
                restantes: RefCell::new(vec![]),
                respuesta_tras_lanzar: Decision::SinDecision,
                registrados: RefCell::new(vec![]),
                orden: RefCell::new(vec![]),
            }
        }
    }

    impl Puertos for Falso {
        fn guardar_diagnostico(&self, crudo: &str) {
            self.diagnosticos.borrow_mut().push(crudo.into());
        }
        fn enviar(&self, _: &Aviso) -> bool {
            self.orden.borrow_mut().push("enviar");
            self.envios.set(self.envios.get() + 1);
            self.popup_vivo
        }
        fn lanzar_popup(&self, aviso: &Aviso) -> bool {
            self.reloj.set(self.reloj.get() + self.tarda_en_lanzar_ms);
            self.lanzados.borrow_mut().push(aviso.clone());
            self.lanza_ok
        }
        fn pedir(&self, aviso: &Aviso, pedido: &Pedido, restante_ms: u64) -> Option<Decision> {
            self.orden.borrow_mut().push("pedir");
            self.restantes.borrow_mut().push(restante_ms);
            self.pedidos.borrow_mut().push((aviso.clone(), *pedido));
            self.popup_vivo.then_some(self.respuesta)
        }
        fn esperar_pedido(&self, pedido: &Pedido, plazo: &Plazo) -> Decision {
            self.esperados.borrow_mut().push((*pedido, plazo.restante_ms(self.reloj.get())));
            self.respuesta_tras_lanzar
        }
        fn ahora_ms(&self) -> u64 {
            self.reloj.get()
        }
        fn registrar(&self, evento: &Evento) {
            self.orden.borrow_mut().push("registrar");
            self.registrados.borrow_mut().push(evento.clone());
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

    const PERMISO: &str = r#"{"hook_event_name":"PermissionRequest","session_id":"a-1","cwd":"C:/r/ordenes","tool_name":"Bash","tool_input":{"command":"git push"}}"#;

    #[test]
    fn el_permiso_con_el_popup_vivo_espera_y_devuelve_la_decision() {
        for d in [Decision::Permitir, Decision::Rechazar, Decision::SinDecision] {
            let f = Falso { respuesta: d, ..Falso::nuevo(true, true) };
            assert_eq!(procesar(PERMISO, &ctx(), &f), Resultado::Decidido(d));
            let pedidos = f.pedidos.borrow();
            assert_eq!(pedidos.len(), 1);
            assert_eq!((pedidos[0].0.resumen.as_str(), pedidos[0].1.id, pedidos[0].1.espera_segundos), ("git push", 1, 300));
            assert_eq!((f.envios.get(), f.lanzados.borrow().len(), f.esperados.borrow().len()), (0, 0, 0));
        }
    }

    #[test]
    fn el_permiso_sin_popup_lo_lanza_y_se_engancha_al_pedido() {
        let f = Falso { respuesta_tras_lanzar: Decision::Rechazar, ..Falso::nuevo(false, true) };
        assert_eq!(procesar(PERMISO, &ctx(), &f), Resultado::Decidido(Decision::Rechazar));
        assert_eq!(f.lanzados.borrow().len(), 1);
        assert_eq!(f.lanzados.borrow()[0].pedido, Some(Pedido { id: 1, botones: true, completa: true, espera_segundos: 300 }));
        assert_eq!(*f.esperados.borrow(), vec![(Pedido { id: 1, botones: true, completa: true, espera_segundos: 300 }, 300_000)]);
    }

    #[test]
    fn la_espera_de_la_decision_cuenta_desde_que_arranco_el_hook() {
        let f = Falso::nuevo(true, true);
        procesar(PERMISO, &ctx(), &f);
        assert_eq!(*f.restantes.borrow(), vec![300_000]);
    }

    #[test]
    fn lanzar_el_popup_descuenta_del_mismo_plazo() {
        let f = Falso { tarda_en_lanzar_ms: 3_000, ..Falso::nuevo(false, true) };
        procesar(PERMISO, &ctx(), &f);
        let esperados = f.esperados.borrow();
        assert_eq!(esperados.len(), 1);
        assert_eq!(esperados[0].1, 297_000);
    }

    #[test]
    fn la_espera_mas_larga_que_el_hook_se_topa_antes_de_contar() {
        let c = Contexto { permiso_espera_segundos: 5_000, ..ctx() };
        let f = Falso::nuevo(true, true);
        procesar(PERMISO, &c, &f);
        assert_eq!(*f.restantes.borrow(), vec![340_000]);
    }

    #[test]
    fn si_lanzar_el_popup_se_come_todo_el_plazo_no_espera_mas() {
        let f = Falso { tarda_en_lanzar_ms: 300_000, respuesta_tras_lanzar: Decision::Permitir, ..Falso::nuevo(false, true) };
        assert_eq!(procesar(PERMISO, &ctx(), &f), Resultado::Decidido(Decision::SinDecision));
        assert_eq!(f.esperados.borrow().len(), 0);
    }

    #[test]
    fn el_permiso_sin_popup_que_no_se_puede_lanzar_no_decide_y_no_espera() {
        let f = Falso::nuevo(false, false);
        assert_eq!(procesar(PERMISO, &ctx(), &f), Resultado::Decidido(Decision::SinDecision));
        assert_eq!((f.lanzados.borrow().len(), f.esperados.borrow().len()), (1, 0));
    }

    fn opencode(extra: &str) -> String {
        format!(r#"{{"agente":"opencode","sesion":"ses_1","cwd":"C:/r/ordenes",{extra}}}"#)
    }

    #[test]
    fn un_terminado_de_opencode_se_registra_y_se_envia_con_su_agente() {
        let f = Falso::nuevo(true, true);
        let crudo = opencode(r#""evento":"terminado","resumen":"Listo.","duracion_segundos":90"#);
        assert_eq!(procesar(&crudo, &ctx(), &f), Resultado::Enviado);
        assert_eq!(*f.orden.borrow(), ["registrar", "enviar"]);
        let r = f.registrados.borrow();
        assert_eq!((r[0].agente, r[0].sesion.as_str(), r[0].duracion_s, r[0].suprimido), (crate::aviso::Agente::Opencode, "ses_1", Some(90), false));
    }

    #[test]
    fn un_terminado_corto_de_opencode_se_registra_suprimido_y_no_avisa() {
        let f = Falso::nuevo(true, true);
        let c = Contexto { min_turno_segundos: 30, ..ctx() };
        assert_eq!(procesar(&opencode(r#""evento":"terminado","resumen":"ok","duracion_segundos":4"#), &c, &f), Resultado::Ignorado);
        assert_eq!((f.envios.get(), f.lanzados.borrow().len(), f.registrados.borrow().len()), (0, 0, 1));
        assert!(f.registrados.borrow()[0].suprimido);
    }

    #[test]
    fn el_permiso_de_opencode_espera_la_decision_y_la_devuelve_para_opencode() {
        let crudo = opencode(r#""evento":"permiso","herramienta":"bash","accion":"git push""#);
        for d in [Decision::Permitir, Decision::Rechazar, Decision::SinDecision] {
            let f = Falso { respuesta: d, ..Falso::nuevo(true, true) };
            assert_eq!(procesar(&crudo, &ctx(), &f), Resultado::DecididoOpencode(d));
            let pedidos = f.pedidos.borrow();
            assert_eq!((pedidos[0].0.resumen.as_str(), pedidos[0].0.agente), ("git push", crate::aviso::Agente::Opencode));
        }
        // Sin popup: lo lanza y se engancha, igual que con Claude Code.
        let f = Falso { respuesta_tras_lanzar: Decision::Permitir, ..Falso::nuevo(false, true) };
        assert_eq!(procesar(&crudo, &ctx(), &f), Resultado::DecididoOpencode(Decision::Permitir));
        // Y el de Claude Code sigue siendo el de siempre.
        assert_eq!(procesar(PERMISO, &ctx(), &Falso::nuevo(true, true)), Resultado::Decidido(Decision::SinDecision));
    }

    #[test]
    fn una_pregunta_o_un_permiso_sin_botones_de_opencode_no_esperan() {
        for crudo in [opencode(r#""evento":"pregunta","pregunta":"¿A o B?""#), opencode(r#""evento":"permiso","accion":"ls""#)] {
            let f = Falso::nuevo(true, true);
            assert_eq!(procesar(&crudo, &ctx(), &f), Resultado::Enviado, "{crudo}");
            assert_eq!(f.pedidos.borrow().len(), 0);
        }
    }

    #[test]
    fn un_payload_de_opencode_que_no_cumple_el_contrato_se_ignora_sin_registrar() {
        for crudo in [opencode(r#""evento":"nuevo""#), r#"{"agente":"opencode","evento":"terminado","cwd":"C:/r"}"#.to_string(), r#"{"agente":"opencode""#.to_string()] {
            let f = Falso::nuevo(true, true);
            let r = procesar(&crudo, &ctx(), &f);
            assert!(matches!(r, Resultado::Ignorado | Resultado::Invalido), "{crudo}");
            assert_eq!((f.envios.get(), f.registrados.borrow().len()), (0, 0));
        }
    }

    #[test]
    fn cada_aviso_se_registra_antes_de_entregarse() {
        let f = Falso::nuevo(true, true);
        procesar(STOP, &Contexto { ahora_ms: 5_000, ..ctx() }, &f);
        assert_eq!(*f.orden.borrow(), ["registrar", "enviar"]);
        let r = f.registrados.borrow();
        assert_eq!((r.len(), r[0].ts, r[0].sesion.as_str(), r[0].proyecto.as_str(), r[0].evento.clone()), (1, 5_000, "a-1", "ordenes", crate::aviso::Estado::Termino));
        assert!(!r[0].suprimido);
    }

    #[test]
    fn un_turno_corto_suprimido_igual_se_registra_sin_avisar() {
        let pedido = r#"{"type":"user","timestamp":"2026-11-30T14:03:12Z","message":{"content":"hacé esto"}}"#;
        let leer = |_: &str| Some(pedido.to_string());
        let t0 = 1_796_047_392_000;
        let c = Contexto { ahora_ms: t0 + 5_000, min_turno_segundos: 30, leer_archivo: &leer, ..ctx() };
        let crudo = r#"{"hook_event_name":"Stop","session_id":"a-1","cwd":"C:/r/ordenes","last_assistant_message":"Listo.","transcript_path":"t.jsonl"}"#;
        let f = Falso::nuevo(true, true);
        assert_eq!(procesar(crudo, &c, &f), Resultado::Ignorado);
        let r = f.registrados.borrow();
        assert_eq!((r.len(), r[0].suprimido, r[0].inicio, r[0].duracion_s), (1, true, Some(t0), Some(5)));
        assert_eq!(f.envios.get(), 0);
    }

    #[test]
    fn el_permiso_con_botones_se_registra_antes_de_esperar_la_decision() {
        let f = Falso::nuevo(true, true);
        procesar(PERMISO, &ctx(), &f);
        assert_eq!(*f.orden.borrow(), ["registrar", "pedir"]);
        assert_eq!(f.registrados.borrow()[0].evento, crate::aviso::Estado::Permiso);
    }

    #[test]
    fn lo_invalido_y_lo_ignorado_no_se_registran() {
        for crudo in ["", "{no", r#"{"hook_event_name":"Notification","notification_type":"idle_prompt","cwd":"C:/r/a"}"#, r#"{"hook_event_name":"SubagentStop","cwd":"C:/r/a"}"#] {
            let f = Falso::nuevo(true, true);
            procesar(crudo, &ctx(), &f);
            assert!(f.registrados.borrow().is_empty(), "{crudo}");
        }
    }

    #[test]
    fn el_permiso_sin_botones_avisa_pero_no_espera() {
        let crudo = r#"{"hook_event_name":"PermissionRequest","session_id":"a-1","cwd":"C:/r/ordenes","tool_name":"AskUserQuestion","tool_input":{"questions":[]}}"#;
        let f = Falso::nuevo(true, true);
        assert_eq!(procesar(crudo, &ctx(), &f), Resultado::Enviado);
        assert_eq!((f.envios.get(), f.pedidos.borrow().len()), (1, 0));
        let f = Falso::nuevo(false, true);
        assert_eq!(procesar(crudo, &ctx(), &f), Resultado::Lanzado);
        assert_eq!(f.esperados.borrow().len(), 0);
    }

    #[test]
    fn con_espera_cero_el_permiso_no_espera() {
        let c = Contexto { permiso_espera_segundos: 0, ..ctx() };
        let f = Falso::nuevo(true, true);
        assert_eq!(procesar(PERMISO, &c, &f), Resultado::Enviado);
        assert_eq!(f.pedidos.borrow().len(), 0);
    }

    #[test]
    fn el_permission_prompt_de_notification_avisa_pero_no_espera() {
        let crudo = r#"{"hook_event_name":"Notification","notification_type":"permission_prompt","message":"x","cwd":"C:/r/a"}"#;
        let f = Falso::nuevo(true, true);
        assert_eq!(procesar(crudo, &ctx(), &f), Resultado::Enviado);
        assert_eq!((f.envios.get(), f.pedidos.borrow().len(), f.lanzados.borrow().len()), (1, 0, 0));
        let f = Falso::nuevo(false, true);
        assert_eq!(procesar(crudo, &ctx(), &f), Resultado::Lanzado);
        let lanzados = f.lanzados.borrow();
        assert_eq!((lanzados[0].desde_notificacion, lanzados[0].pedido), (true, None));
        assert_eq!(f.esperados.borrow().len(), 0);
    }

    #[test]
    fn un_permiso_roto_no_decide_nada() {
        let f = Falso::nuevo(true, true);
        assert_eq!(procesar(r#"{"hook_event_name":"PermissionRequest""#, &ctx(), &f), Resultado::Invalido);
        assert_eq!(f.pedidos.borrow().len(), 0);
    }
}
