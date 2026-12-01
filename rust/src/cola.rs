//! Cola de chats que esperan por vos: la lógica pura (el reloj entra de afuera, en ms). Una entrada por sesión.
//! "El próximo" es el chat que espera una respuesta más viejo; sin ninguno, el "Terminó" sin ver más viejo.

use crate::celular::Espera;
use crate::origen::Origen;
use crate::uri::Destino;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clase {
    /// Permiso o pregunta: Claude está bloqueado hasta que contestes. Vence solo a `ESPERA_MAXIMA_MINUTOS`.
    Espera,
    /// Terminó: vence a los `cola_termino_minutos`.
    Termino,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entrada {
    pub clave: String,
    pub clase: Clase,
    pub desde_ms: u64,
    pub destino: Destino,
    /// Lo que hace falta para saber si ya estás mirando ese chat.
    pub proyecto: String,
    pub worktree: String,
    /// Lo que el aviso al celular necesita; solo en las esperas (permiso o pregunta).
    pub espera: Option<Espera>,
}

/// Quién identifica a un chat: su sesión, o su carpeta si el aviso vino sin sesión.
pub fn clave(sesion: &str, cwd: &str) -> String {
    if sesion.is_empty() { format!("cwd:{cwd}") } else { sesion.to_string() }
}

/// Techo de una espera (permiso o pregunta sin contestar): pasado este rato deja de ser vigente y no mantiene vivo al popup.
pub const ESPERA_MAXIMA_MINUTOS: u64 = 120;
pub const ESPERA_MAXIMA_MS: u64 = ESPERA_MAXIMA_MINUTOS * 60_000;

/// ¿Hay que escuchar los cambios de ventana al frente? Mientras haya una tarjeta a la vista o un chat en la cola:
/// las entradas viven más que sus tarjetas y hay que sacarlas cuando vas a ese chat.
pub fn debe_enganchar_foco(ventana_visible: bool, cola_vacia: bool) -> bool {
    ventana_visible || !cola_vacia
}

pub struct Cola {
    entradas: Vec<Entrada>,
    vigencia_termino_ms: u64,
}

impl Cola {
    pub fn nueva(vigencia_termino_ms: u64) -> Self {
        Cola { entradas: vec![], vigencia_termino_ms }
    }

    /// Anota el chat. Un aviso nuevo de la misma sesión reemplaza al anterior (y vuelve a empezar su espera).
    /// Un chat que no se puede enfocar (origen desconocido) no entra, pero igual saca al viejo: ya no es vigente.
    pub fn agregar(&mut self, entrada: Entrada) {
        self.quitar(&entrada.clave);
        if entrada.destino.origen != Origen::Ninguno {
            self.entradas.push(entrada);
        }
    }

    pub fn quitar(&mut self, clave: &str) -> bool {
        let antes = self.entradas.len();
        self.entradas.retain(|e| e.clave != clave);
        self.entradas.len() != antes
    }

    /// Tira lo vencido: los "Terminó" a su vigencia y las esperas a su techo. Devuelve cuántos.
    pub fn purgar(&mut self, ahora_ms: u64) -> usize {
        let antes = self.entradas.len();
        let termino = self.vigencia_termino_ms;
        self.entradas.retain(|e| {
            let limite = if e.clase == Clase::Termino { termino } else { ESPERA_MAXIMA_MS };
            ahora_ms.saturating_sub(e.desde_ms) < limite
        });
        antes - self.entradas.len()
    }

    /// Saca y devuelve el próximo chat que `vivo` acepta. Los que ya no existen y estaban antes en el orden se tiran
    /// (hasta `tope` intentos: lo que quede más allá espera a la próxima vez).
    pub fn tomar(&mut self, ahora_ms: u64, vivo: &dyn Fn(&Destino) -> bool, tope: usize) -> Option<Entrada> {
        self.purgar(ahora_ms);
        for _ in 0..tope {
            let i = self.proxima()?;
            let e = self.entradas.remove(i);
            if vivo(&e.destino) {
                return Some(e);
            }
        }
        None
    }

    /// Posición del próximo: la espera más vieja y, si no hay, el "Terminó" más viejo (empate: el que llegó antes).
    fn proxima(&self) -> Option<usize> {
        let mejor = |clase: Clase| self.entradas.iter().enumerate().filter(|(_, e)| e.clase == clase).min_by_key(|(_, e)| e.desde_ms).map(|(i, _)| i);
        mejor(Clase::Espera).or_else(|| mejor(Clase::Termino))
    }

    /// Las esperas que `quiere` acepta y que todavía no se empujaron; las deja marcadas para no repetir. Una espera nueva
    /// de la misma sesión reemplaza a la vieja y vuelve a poder empujarse (es otra espera).
    pub fn esperas_a_empujar(&mut self, quiere: &dyn Fn(&Entrada) -> bool) -> Vec<Entrada> {
        let mut elegidas = vec![];
        for e in &mut self.entradas {
            if e.clase == Clase::Espera && e.espera.as_ref().is_some_and(|x| !x.empujada) && quiere(e) {
                if let Some(x) = e.espera.as_mut() {
                    x.empujada = true;
                }
                elegidas.push(e.clone());
            }
        }
        elegidas
    }

    /// ¿Queda alguna espera (permiso o pregunta) en la cola?
    pub fn hay_esperas(&self) -> bool {
        self.entradas.iter().any(|e| e.clase == Clase::Espera)
    }

    /// Saca los chats que `visto` dice que ya tenés al frente. Devuelve cuántos.
    pub fn quitar_vistos(&mut self, visto: &dyn Fn(&Entrada) -> bool) -> usize {
        let antes = self.entradas.len();
        self.entradas.retain(|e| !visto(e));
        antes - self.entradas.len()
    }

    /// ¿Puede cerrarse el popup? Sin tarjetas, sin tarjetas saliendo y con la cola vacía tras tirar lo vencido.
    pub fn puede_cerrarse(&mut self, ahora_ms: u64, tarjetas: usize, saliendo: usize) -> bool {
        self.purgar(ahora_ms);
        tarjetas == 0 && saliendo == 0 && self.entradas.is_empty()
    }

    pub fn vacia(&self) -> bool {
        self.entradas.is_empty()
    }

    #[cfg(test)]
    pub fn entradas(&self) -> &[Entrada] {
        &self.entradas
    }
}

// Modos de falla:
// - Cola vacía -> tomar da None, purgar 0, quitar false.
// - Misma sesión dos veces -> una sola entrada, la nueva (con su hora). Sin sesión se usa la carpeta.
// - Empate de hora -> orden de llegada. Reloj hacia atrás -> nada vence.
// - Vencimiento: justo en el límite ya venció; la espera vence recién a su techo (ESPERA_MAXIMA_MINUTOS), no antes. Vigencia 0 -> el "Terminó" no se encola de hecho.
// - Destino muerto -> se tira y se prueba el siguiente, hasta un tope. Ninguno vivo -> None.
// - Chat ya al frente -> quitar_vistos lo saca (antes de elegir el próximo, al cambiar el foco y en cada tic de inactividad).
// - Hook de foco: activo con tarjeta a la vista o cola con chats; se suelta solo con ambas vacías.
// - Origen desconocido -> no entra (no hay a dónde llevarte).
#[cfg(test)]
mod tests {
    use super::*;
    use crate::celular::Tipo;

    const MIN: u64 = 60_000;

    fn destino(n: i64) -> Destino {
        Destino { cwd: format!("C:\\p{n}"), sesion: format!("s{n}"), chat: true, origen: Origen::Ventana { hwnd: n, titulo: String::new() } }
    }

    fn entrada(sesion: &str, clase: Clase, desde_ms: u64) -> Entrada {
        let espera = (clase == Clase::Espera).then(|| Espera { tipo: Tipo::Permiso, herramienta: "Bash".into(), empujada: false });
        Entrada { clave: sesion.into(), clase, desde_ms, destino: destino(1), proyecto: "p".into(), worktree: String::new(), espera }
    }

    fn claves(c: &Cola) -> Vec<&str> {
        c.entradas().iter().map(|e| e.clave.as_str()).collect()
    }

    fn todos(_: &Destino) -> bool {
        true
    }

    fn sacar_todo(c: &mut Cola, ahora: u64) -> Vec<String> {
        let mut v = vec![];
        while let Some(e) = c.tomar(ahora, &todos, 8) {
            v.push(e.clave);
        }
        v
    }

    #[test]
    fn la_clave_es_la_sesion_o_la_carpeta_si_no_hay() {
        assert_eq!(clave("abc", "C:\\x"), "abc");
        assert_eq!(clave("", "C:\\x"), "cwd:C:\\x");
        assert_ne!(clave("", "C:\\x"), clave("", "C:\\y"));
    }

    #[test]
    fn una_cola_nueva_esta_vacia_y_no_da_nada() {
        let mut c = Cola::nueva(30 * MIN);
        assert!(c.vacia());
        assert_eq!(c.tomar(0, &todos, 8), None);
        assert_eq!(c.purgar(u64::MAX), 0);
        assert!(!c.quitar("nada"));
    }

    #[test]
    fn los_que_esperan_van_primero_y_el_mas_viejo_antes() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(entrada("t1", Clase::Termino, 100));
        c.agregar(entrada("e2", Clase::Espera, 500));
        c.agregar(entrada("e1", Clase::Espera, 200));
        c.agregar(entrada("t0", Clase::Termino, 50));
        assert_eq!(sacar_todo(&mut c, 600), ["e1", "e2", "t0", "t1"]);
        assert!(c.vacia());
    }

    #[test]
    fn un_empate_se_resuelve_por_orden_de_llegada() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(entrada("a", Clase::Espera, 100));
        c.agregar(entrada("b", Clase::Espera, 100));
        c.agregar(entrada("c", Clase::Termino, 10));
        c.agregar(entrada("d", Clase::Termino, 10));
        assert_eq!(sacar_todo(&mut c, 200), ["a", "b", "c", "d"]);
    }

    #[test]
    fn un_aviso_nuevo_de_la_misma_sesion_reemplaza_al_viejo() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(entrada("a", Clase::Termino, 100));
        c.agregar(entrada("b", Clase::Espera, 150));
        c.agregar(entrada("a", Clase::Espera, 300));
        assert_eq!(claves(&c), ["b", "a"]);
        let a = c.entradas().iter().find(|e| e.clave == "a").unwrap();
        assert_eq!((a.clase, a.desde_ms), (Clase::Espera, 300));
        // con la misma clase también: espera desde el aviso nuevo, no desde el viejo
        c.agregar(entrada("b", Clase::Espera, 400));
        assert_eq!(sacar_todo(&mut c, 500), ["a", "b"]);
    }

    #[test]
    fn un_termino_nuevo_reemplaza_a_una_espera_de_la_misma_sesion() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(entrada("a", Clase::Espera, 100));
        c.agregar(entrada("a", Clase::Termino, 200));
        assert_eq!(c.entradas().len(), 1);
        assert_eq!(c.entradas()[0].clase, Clase::Termino);
    }

    #[test]
    fn quitar_saca_solo_esa_sesion() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(entrada("a", Clase::Espera, 1));
        c.agregar(entrada("b", Clase::Termino, 2));
        assert!(c.quitar("a"));
        assert!(!c.quitar("a"));
        assert_eq!(claves(&c), ["b"]);
    }

    #[test]
    fn el_termino_vence_justo_en_el_limite_y_la_espera_en_su_techo() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(entrada("t", Clase::Termino, 1_000));
        c.agregar(entrada("e", Clase::Espera, 1_000));
        assert_eq!(c.purgar(1_000 + 30 * MIN - 1), 0);
        assert_eq!(c.entradas().len(), 2);
        assert_eq!(c.purgar(1_000 + 30 * MIN), 1);
        assert_eq!(claves(&c), ["e"]);
        assert_eq!(c.purgar(1_000 + ESPERA_MAXIMA_MS - 1), 0);
        assert_eq!(claves(&c), ["e"]);
    }

    #[test]
    fn la_espera_vence_a_su_techo_y_no_antes() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(entrada("e", Clase::Espera, 1_000));
        assert_eq!(c.purgar(1_000 + ESPERA_MAXIMA_MS - 1), 0);
        assert_eq!(claves(&c), ["e"]);
        assert_eq!(c.purgar(1_000 + ESPERA_MAXIMA_MS), 1);
        assert!(c.vacia());
    }

    #[test]
    fn la_espera_vencida_no_se_entrega_con_tomar() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(entrada("e", Clase::Espera, 0));
        c.agregar(entrada("t", Clase::Termino, ESPERA_MAXIMA_MS));
        assert_eq!(c.tomar(ESPERA_MAXIMA_MS, &todos, 8).map(|e| e.clave), Some("t".into()));
    }

    #[test]
    fn el_termino_y_la_espera_vencen_cada_uno_a_lo_suyo() {
        let mut c = Cola::nueva(10 * MIN);
        c.agregar(entrada("t", Clase::Termino, 0));
        c.agregar(entrada("e", Clase::Espera, 0));
        assert_eq!(c.purgar(10 * MIN), 1);
        assert_eq!(claves(&c), ["e"]);
        assert_eq!(c.purgar(ESPERA_MAXIMA_MS), 1);
    }

    #[test]
    fn puede_cerrarse_solo_sin_tarjetas_ni_salidas_ni_cola() {
        let mut c = Cola::nueva(30 * MIN);
        assert!(c.puede_cerrarse(0, 0, 0));
        assert!(!c.puede_cerrarse(0, 1, 0));
        assert!(!c.puede_cerrarse(0, 0, 1));
        c.agregar(entrada("e", Clase::Espera, 0));
        assert!(!c.puede_cerrarse(ESPERA_MAXIMA_MS - 1, 0, 0));
        assert!(!c.vacia());
    }

    #[test]
    fn una_espera_vencida_deja_cerrar_el_popup() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(entrada("e", Clase::Espera, 0));
        assert!(c.puede_cerrarse(ESPERA_MAXIMA_MS, 0, 0));
        assert!(c.vacia());
        // con una tarjeta viva no se cierra aunque la cola se haya vaciado
        c.agregar(entrada("e2", Clase::Espera, 0));
        assert!(!c.puede_cerrarse(ESPERA_MAXIMA_MS, 1, 0));
    }

    #[test]
    fn el_foco_se_escucha_con_tarjeta_o_con_cola() {
        assert!(debe_enganchar_foco(true, true));
        assert!(debe_enganchar_foco(false, false));
        assert!(debe_enganchar_foco(true, false));
        assert!(!debe_enganchar_foco(false, true));
    }

    #[test]
    fn quitar_vistos_saca_solo_los_que_ya_estas_mirando() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(entrada("a", Clase::Espera, 1));
        c.agregar(entrada("b", Clase::Termino, 2));
        c.agregar(entrada("c", Clase::Espera, 3));
        assert_eq!(c.quitar_vistos(&|e| e.clave != "b"), 2);
        assert_eq!(claves(&c), ["b"]);
        assert_eq!(c.quitar_vistos(&|e| e.clave != "b"), 0); // repetido: nada nuevo
        assert_eq!(c.quitar_vistos(&|_| true), 1);
        assert!(c.vacia());
        assert_eq!(c.quitar_vistos(&|_| true), 0); // vacía
    }

    #[test]
    fn tomar_no_entrega_un_termino_vencido() {
        let mut c = Cola::nueva(MIN);
        c.agregar(entrada("t", Clase::Termino, 0));
        assert_eq!(c.tomar(MIN, &todos, 8), None);
        assert!(c.vacia());
    }

    #[test]
    fn un_reloj_que_va_para_atras_no_vence_nada() {
        let mut c = Cola::nueva(MIN);
        c.agregar(entrada("t", Clase::Termino, 5_000));
        assert_eq!(c.purgar(1_000), 0);
        assert_eq!(c.tomar(1_000, &todos, 8).map(|e| e.clave), Some("t".into()));
    }

    #[test]
    fn vigencia_cero_vence_enseguida() {
        let mut c = Cola::nueva(0);
        c.agregar(entrada("t", Clase::Termino, 7));
        c.agregar(entrada("e", Clase::Espera, 7));
        assert_eq!(c.purgar(7), 1);
        assert_eq!(claves(&c), ["e"]);
    }

    #[test]
    fn un_destino_que_ya_no_existe_se_tira_y_se_prueba_el_siguiente() {
        let mut c = Cola::nueva(30 * MIN);
        for (s, h) in [("a", 1), ("b", 2), ("c", 3)] {
            let mut e = entrada(s, Clase::Espera, h as u64);
            e.destino = destino(h);
            c.agregar(e);
        }
        let vivo = |d: &Destino| !matches!(d.origen, Origen::Ventana { hwnd: 1 | 2, .. });
        assert_eq!(c.tomar(10, &vivo, 8).map(|e| e.clave), Some("c".into()));
        assert!(c.vacia());
    }

    #[test]
    fn si_ninguno_existe_devuelve_none_y_deja_la_cola_vacia() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(entrada("a", Clase::Espera, 1));
        c.agregar(entrada("b", Clase::Termino, 2));
        assert_eq!(c.tomar(10, &|_| false, 8), None);
        assert!(c.vacia());
    }

    #[test]
    fn el_tope_limita_cuantos_muertos_se_tiran_por_pulsacion() {
        let mut c = Cola::nueva(30 * MIN);
        for i in 0..5 {
            c.agregar(entrada(&format!("m{i}"), Clase::Espera, i));
        }
        let mut e = entrada("vivo", Clase::Termino, 0);
        e.destino.origen = Origen::Ventana { hwnd: 9, titulo: String::new() };
        c.agregar(e);
        let vivo = |d: &Destino| d.origen == Origen::Ventana { hwnd: 9, titulo: String::new() };
        assert_eq!(c.tomar(10, &vivo, 3), None);
        assert_eq!(claves(&c), ["m3", "m4", "vivo"]);
        assert_eq!(c.tomar(10, &vivo, 3).map(|e| e.clave), Some("vivo".into()));
    }

    #[test]
    fn un_chat_sin_origen_no_entra_pero_saca_al_viejo() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(entrada("a", Clase::Espera, 1));
        let mut nuevo = entrada("a", Clase::Termino, 2);
        nuevo.destino.origen = Origen::Ninguno;
        c.agregar(nuevo);
        assert!(c.vacia());
        let mut solo = entrada("z", Clase::Espera, 3);
        solo.destino.origen = Origen::Ninguno;
        c.agregar(solo);
        assert!(c.vacia());
    }

    #[test]
    fn tomar_saca_de_a_uno_y_es_repetible() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(entrada("a", Clase::Espera, 1));
        c.agregar(entrada("b", Clase::Espera, 2));
        assert_eq!(c.tomar(5, &todos, 8).map(|e| e.clave), Some("a".into()));
        assert_eq!(c.tomar(5, &todos, 8).map(|e| e.clave), Some("b".into()));
        assert_eq!(c.tomar(5, &todos, 8), None);
    }

    fn todas(_: &Entrada) -> bool {
        true
    }

    #[test]
    fn empuja_cada_espera_una_sola_vez() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(entrada("a", Clase::Espera, 0));
        let primera = c.esperas_a_empujar(&todas);
        assert_eq!(primera.iter().map(|e| e.clave.as_str()).collect::<Vec<_>>(), ["a"]);
        assert!(c.esperas_a_empujar(&todas).is_empty());
        assert!(c.entradas()[0].espera.as_ref().is_some_and(|e| e.empujada));
    }

    #[test]
    fn solo_empuja_las_que_el_criterio_acepta_y_las_demas_quedan_para_despues() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(entrada("vieja", Clase::Espera, 0));
        c.agregar(entrada("nueva", Clase::Espera, 100));
        assert_eq!(c.esperas_a_empujar(&|e| e.desde_ms < 50).len(), 1);
        let despues = c.esperas_a_empujar(&todas);
        assert_eq!(despues.iter().map(|e| e.clave.as_str()).collect::<Vec<_>>(), ["nueva"]);
    }

    #[test]
    fn el_termino_nunca_se_empuja_ni_cuenta_como_espera() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(entrada("t", Clase::Termino, 0));
        assert!(c.esperas_a_empujar(&todas).is_empty());
        assert!(!c.hay_esperas());
        c.agregar(entrada("e", Clase::Espera, 0));
        assert!(c.hay_esperas());
    }

    #[test]
    fn una_espera_resuelta_o_vencida_no_se_empuja() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(entrada("a", Clase::Espera, 0));
        c.quitar("a");
        assert!(c.esperas_a_empujar(&todas).is_empty());
        assert!(!c.hay_esperas());
        c.agregar(entrada("b", Clase::Espera, 0));
        c.purgar(ESPERA_MAXIMA_MS);
        assert!(c.esperas_a_empujar(&todas).is_empty());
    }

    #[test]
    fn un_aviso_nuevo_de_la_misma_sesion_es_otra_espera_y_se_puede_empujar_de_nuevo() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(entrada("a", Clase::Espera, 0));
        assert_eq!(c.esperas_a_empujar(&todas).len(), 1);
        c.agregar(entrada("a", Clase::Espera, 500));
        let otra = c.esperas_a_empujar(&todas);
        assert_eq!((otra.len(), otra[0].desde_ms), (1, 500));
    }

    #[test]
    fn sin_esperas_no_hay_nada_que_empujar() {
        let mut c = Cola::nueva(30 * MIN);
        assert!(c.esperas_a_empujar(&todas).is_empty());
        assert!(!c.hay_esperas());
    }
}
