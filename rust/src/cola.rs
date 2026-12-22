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

/// ¿Ya atendiste esa espera? Solo si el chat está al frente Y hubo input tuyo después de que empezó la espera:
/// un chat que quedó al frente mientras te ibas no cuenta como visto. Sin poder medir el input se confía en el frente.
pub fn atendida(en_frente: bool, inactivo_ms: Option<u64>, desde_ms: u64, ahora_ms: u64) -> bool {
    en_frente && inactivo_ms.is_none_or(|inactivo| inactivo < ahora_ms.saturating_sub(desde_ms))
}

/// Cuánto sin tocar nada hace que ya no estás "activo": con el chat al frente y hasta este rato de input, la espera
/// cuenta como atendida en el acto.
pub const ACTIVO_MS: u64 = 60_000;

/// Llega una espera de un chat que ya tenés al frente: ¿se anota para el celular? Solo con el aviso configurado y vos
/// quieto (`ACTIVO_MS` o más sin input). Activo, o sin poder medirlo, ya la estás viendo.
pub fn encolar_en_frente(inactivo_ms: Option<u64>, push_activo: bool) -> bool {
    push_activo && inactivo_ms.is_some_and(|i| i >= ACTIVO_MS)
}

/// ¿Es la misma espera que la anotada? Sí mientras no hayas tocado nada desde que empezó (el permiso y su notificación,
/// un recordatorio). Con input posterior ya la contestaste: lo nuevo es otra espera. Sin poder medir, se asume la misma.
pub fn misma_espera(inactivo_ms: Option<u64>, desde_ms: u64, ahora_ms: u64) -> bool {
    inactivo_ms.is_none_or(|i| i >= ahora_ms.saturating_sub(desde_ms))
}

/// ¿Entra a la cola? El "Terminó" solo si se puede enfocar. Una espera sin origen solo sirve para el celular: entra
/// únicamente con el aviso configurado.
pub fn entra_en_cola(clase: Clase, origen: &Origen, push_activo: bool) -> bool {
    *origen != Origen::Ninguno || (clase == Clase::Espera && push_activo)
}

pub struct Cola {
    entradas: Vec<Entrada>,
    vigencia_termino_ms: u64,
    push_activo: bool,
}

impl Cola {
    pub fn nueva(vigencia_termino_ms: u64) -> Self {
        Cola { entradas: vec![], vigencia_termino_ms, push_activo: true }
    }

    /// Dice si el aviso al celular está configurado (por defecto sí). Sin él, las esperas que solo servirían para el
    /// celular no se anotan.
    pub fn con_push(mut self, push_activo: bool) -> Self {
        self.push_activo = push_activo;
        self
    }

    /// Anota el chat. Un aviso nuevo de la misma sesión reemplaza al anterior, salvo una espera sobre otra espera: es la
    /// misma espera (un permiso y su notificación, o un recordatorio), así que conserva su hora y si ya se empujó.
    /// Un "Terminó" de un chat que no se puede enfocar (origen desconocido) no entra, pero igual saca al viejo: no hay
    /// a dónde llevarte. Una espera sin origen sí entra: no se puede enfocar, pero sí avisar al celular.
    #[cfg(test)]
    pub fn agregar(&mut self, entrada: Entrada) {
        self.agregar_con_presencia(entrada, None);
    }

    /// Como `agregar`, sabiendo cuánto hace que no tocás nada: una espera vieja sobre la que hubo input ya la contestaste,
    /// así que la nueva empieza de cero en vez de fundirse con ella.
    pub fn agregar_con_presencia(&mut self, mut entrada: Entrada, inactivo_ms: Option<u64>) {
        let anterior = self.entradas.iter().position(|e| e.clave == entrada.clave);
        let entra = entra_en_cola(entrada.clase, &entrada.destino.origen, self.push_activo);
        let misma = |i: &usize| misma_espera(inactivo_ms, self.entradas[*i].desde_ms, entrada.desde_ms);
        if let Some(i) = anterior.filter(|&i| entra && entrada.clase == Clase::Espera && self.entradas[i].clase == Clase::Espera).filter(misma) {
            entrada.desde_ms = self.entradas[i].desde_ms;
            let ya_empujada = self.entradas[i].espera.as_ref().is_some_and(|x| x.empujada);
            if let Some(x) = entrada.espera.as_mut() {
                x.empujada |= ya_empujada;
            }
            self.entradas[i] = entrada;
            return;
        }
        self.quitar(&entrada.clave);
        if entra {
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
    /// Los que no se pueden enfocar (origen desconocido) se saltean: quedan para el aviso al celular o para vencer.
    fn proxima(&self) -> Option<usize> {
        let mejor = |clase: Clase| {
            let enfocables = self.entradas.iter().enumerate().filter(|(_, e)| e.clase == clase && e.destino.origen != Origen::Ninguno);
            enfocables.min_by_key(|(_, e)| e.desde_ms).map(|(i, _)| i)
        };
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

    /// ¿Queda alguna espera (permiso o pregunta) que todavía no se empujó al celular? Si no, el reloj del aviso no hace falta.
    pub fn hay_esperas_sin_empujar(&self) -> bool {
        self.entradas.iter().any(|e| e.clase == Clase::Espera && e.espera.as_ref().is_some_and(|x| !x.empujada))
    }

    /// Saca los chats que `visto` dice que ya tenés al frente. Devuelve cuántos.
    pub fn quitar_vistos(&mut self, visto: &dyn Fn(&Entrada) -> bool) -> usize {
        let antes = self.entradas.len();
        self.entradas.retain(|e| !visto(e));
        antes - self.entradas.len()
    }

    /// ¿Puede cerrarse el popup? Sin tarjetas, sin tarjetas saliendo, sin envíos al celular en vuelo y con la cola vacía
    /// tras tirar lo vencido.
    pub fn puede_cerrarse(&mut self, ahora_ms: u64, tarjetas: usize, saliendo: usize, envios: usize) -> bool {
        self.purgar(ahora_ms);
        tarjetas == 0 && saliendo == 0 && envios == 0 && self.entradas.is_empty()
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
// - Origen desconocido -> un "Terminó" no entra (no hay a dónde llevarte); una espera sí (se puede avisar al celular), el atajo la saltea
//   sin gastar intentos y vence a su techo como cualquier espera.
// - Espera sobre espera de la misma sesión -> es la misma espera: conserva su hora y su "ya se empujó"; el resto se actualiza.
//   Un "Terminó" la reemplaza, y una espera que ya se atendió (se quitó) vuelve a empezar de cero.
// - Atendida = chat al frente Y input tuyo posterior al inicio de la espera (frente sin input: te fuiste). Input justo en el
//   inicio no cuenta; sin poder medir el input se confía en el frente.
// - Espera de un chat al frente: se anota solo con el celular configurado y vos quieto ACTIVO_MS; activo (o sin medir) ya la viste.
// - Espera sobre espera: se funde solo sin input tuyo desde que empezó la anterior (input justo en el inicio no cuenta; sin
//   datos se funde); con input posterior es una espera nueva (nueva hora, puede empujarse de nuevo).
// - Sin celular configurado una espera sin origen no entra (ni queda la vieja): el popup puede cerrarse al rato.
// - Reloj del celular: solo mientras quede una espera sin empujar. Popup: no se cierra con un envío al celular en vuelo.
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
        // un Termino nuevo sobre una espera sí empieza de cero
        c.agregar(entrada("b", Clase::Termino, 400));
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
        assert!(c.puede_cerrarse(0, 0, 0, 0));
        assert!(!c.puede_cerrarse(0, 1, 0, 0));
        assert!(!c.puede_cerrarse(0, 0, 1, 0));
        c.agregar(entrada("e", Clase::Espera, 0));
        assert!(!c.puede_cerrarse(ESPERA_MAXIMA_MS - 1, 0, 0, 0));
        assert!(!c.vacia());
    }

    #[test]
    fn una_espera_vencida_deja_cerrar_el_popup() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(entrada("e", Clase::Espera, 0));
        assert!(c.puede_cerrarse(ESPERA_MAXIMA_MS, 0, 0, 0));
        assert!(c.vacia());
        // con una tarjeta viva no se cierra aunque la cola se haya vaciado
        c.agregar(entrada("e2", Clase::Espera, 0));
        assert!(!c.puede_cerrarse(ESPERA_MAXIMA_MS, 1, 0, 0));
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
    fn un_termino_sin_origen_no_entra_pero_saca_al_viejo() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(entrada("a", Clase::Espera, 1));
        c.agregar(sin_origen("a", Clase::Termino, 2));
        assert!(c.vacia());
        c.agregar(sin_origen("z", Clase::Termino, 3));
        assert!(c.vacia());
    }

    fn sin_origen(sesion: &str, clase: Clase, desde_ms: u64) -> Entrada {
        let mut e = entrada(sesion, clase, desde_ms);
        e.destino.origen = Origen::Ninguno;
        e
    }

    fn enfocable(d: &Destino) -> bool {
        d.origen != Origen::Ninguno
    }

    #[test]
    fn una_espera_sin_origen_entra_para_poder_avisarte_al_celular() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(sin_origen("z", Clase::Espera, 3));
        assert_eq!(claves(&c), ["z"]);
        assert_eq!(c.esperas_a_empujar(&todas).len(), 1);
    }

    #[test]
    fn el_atajo_se_salta_las_esperas_sin_origen_sin_gastar_intentos_ni_tirarlas() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(sin_origen("n1", Clase::Espera, 1));
        c.agregar(sin_origen("n2", Clase::Espera, 2));
        c.agregar(entrada("vivo", Clase::Termino, 3));
        // aunque sean más viejas y haya un solo intento, entrega el vivo
        assert_eq!(c.tomar(10, &enfocable, 1).map(|e| e.clave), Some("vivo".into()));
        assert_eq!(claves(&c), ["n1", "n2"]);
        assert_eq!(c.tomar(10, &todos, 8), None); // solo quedan las que no se pueden enfocar
        assert_eq!(claves(&c), ["n1", "n2"]);
    }

    #[test]
    fn una_espera_sin_origen_vence_a_su_techo_como_cualquier_espera() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(sin_origen("n", Clase::Espera, 0));
        assert_eq!(c.purgar(ESPERA_MAXIMA_MS - 1), 0);
        assert_eq!(c.purgar(ESPERA_MAXIMA_MS), 1);
    }

    #[test]
    fn un_termino_sin_origen_termina_la_espera_de_su_sesion_y_no_entra() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(sin_origen("n", Clase::Espera, 0));
        c.agregar(sin_origen("n", Clase::Termino, 1));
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
        assert!(!c.hay_esperas_sin_empujar());
        c.agregar(entrada("e", Clase::Espera, 0));
        assert!(c.hay_esperas_sin_empujar());
    }

    #[test]
    fn una_espera_resuelta_o_vencida_no_se_empuja() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(entrada("a", Clase::Espera, 0));
        c.quitar("a");
        assert!(c.esperas_a_empujar(&todas).is_empty());
        assert!(!c.hay_esperas_sin_empujar());
        c.agregar(entrada("b", Clase::Espera, 0));
        c.purgar(ESPERA_MAXIMA_MS);
        assert!(c.esperas_a_empujar(&todas).is_empty());
    }

    #[test]
    fn un_aviso_repetido_de_la_misma_espera_conserva_su_hora_y_no_se_empuja_de_nuevo() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(entrada("a", Clase::Espera, 0));
        assert_eq!(c.esperas_a_empujar(&todas).len(), 1);
        let mut repetida = entrada("a", Clase::Espera, 500);
        repetida.espera = Some(Espera { tipo: Tipo::Pregunta, herramienta: "Otra".into(), empujada: false });
        c.agregar(repetida);
        assert_eq!(c.entradas().len(), 1);
        assert!(c.esperas_a_empujar(&todas).is_empty());
        let e = &c.entradas()[0];
        assert_eq!(e.desde_ms, 0);
        let x = e.espera.as_ref().unwrap();
        assert_eq!((x.tipo, x.herramienta.as_str(), x.empujada), (Tipo::Pregunta, "Otra", true));
    }

    #[test]
    fn un_aviso_repetido_sin_empujar_conserva_la_hora_y_actualiza_el_resto() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(entrada("a", Clase::Espera, 100));
        let mut repetida = entrada("a", Clase::Espera, 900);
        repetida.destino = destino(7);
        repetida.proyecto = "nuevo".into();
        c.agregar(repetida);
        let e = &c.entradas()[0];
        assert_eq!((e.desde_ms, e.destino.clone(), e.proyecto.as_str()), (100, destino(7), "nuevo"));
        assert!(!e.espera.as_ref().unwrap().empujada);
        // sigue ordenada por su hora original
        c.agregar(entrada("b", Clase::Espera, 500));
        assert_eq!(sacar_todo(&mut c, 1_000), ["a", "b"]);
    }

    #[test]
    fn un_termino_termina_la_espera_y_la_siguiente_espera_es_otra_nueva() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(entrada("a", Clase::Espera, 0));
        assert_eq!(c.esperas_a_empujar(&todas).len(), 1);
        c.agregar(entrada("a", Clase::Termino, 200));
        assert_eq!((c.entradas()[0].clase, c.entradas()[0].desde_ms), (Clase::Termino, 200));
        c.agregar(entrada("a", Clase::Espera, 500));
        let otra = c.esperas_a_empujar(&todas);
        assert_eq!((otra.len(), otra[0].desde_ms), (1, 500));
    }

    #[test]
    fn una_espera_atendida_se_quita_y_la_que_viene_despues_es_otra_espera() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(entrada("a", Clase::Espera, 0));
        assert_eq!(c.esperas_a_empujar(&todas).len(), 1);
        assert_eq!(c.quitar_vistos(&|_| true), 1);
        c.agregar(entrada("a", Clase::Espera, 900));
        let otra = c.esperas_a_empujar(&todas);
        assert_eq!((otra.len(), otra[0].desde_ms), (1, 900));
    }

    #[test]
    fn el_aviso_repetido_de_otra_sesion_no_se_mezcla() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(entrada("a", Clase::Espera, 0));
        assert_eq!(c.esperas_a_empujar(&todas).len(), 1);
        c.agregar(entrada("b", Clase::Espera, 50));
        assert_eq!(c.esperas_a_empujar(&todas).iter().map(|e| e.clave.as_str()).collect::<Vec<_>>(), ["b"]);
    }

    #[test]
    fn el_reloj_de_la_cola_solo_corre_si_queda_alguna_espera_sin_empujar() {
        let mut c = Cola::nueva(30 * MIN);
        assert!(!c.hay_esperas_sin_empujar());
        c.agregar(entrada("t", Clase::Termino, 0));
        assert!(!c.hay_esperas_sin_empujar());
        c.agregar(entrada("a", Clase::Espera, 0));
        assert!(c.hay_esperas_sin_empujar());
        c.esperas_a_empujar(&todas);
        assert!(!c.hay_esperas_sin_empujar()); // todas empujadas: nada que vigilar
        c.agregar(entrada("b", Clase::Espera, 5));
        assert!(c.hay_esperas_sin_empujar()); // una nueva lo reactiva
        c.agregar(entrada("b", Clase::Espera, 9)); // repetida: sigue sin empujar
        assert!(c.hay_esperas_sin_empujar());
    }

    #[test]
    fn una_espera_repetida_ya_empujada_no_reactiva_el_reloj() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(entrada("a", Clase::Espera, 0));
        c.esperas_a_empujar(&todas);
        c.agregar(entrada("a", Clase::Espera, 100));
        assert!(!c.hay_esperas_sin_empujar());
    }

    #[test]
    fn el_popup_no_se_cierra_con_un_envio_al_celular_en_vuelo() {
        let mut c = Cola::nueva(30 * MIN);
        assert!(c.puede_cerrarse(0, 0, 0, 0));
        assert!(!c.puede_cerrarse(0, 0, 0, 1));
        assert!(!c.puede_cerrarse(0, 0, 0, 3));
        assert!(c.puede_cerrarse(0, 0, 0, 0)); // terminó el envío: ya puede
    }

    #[test]
    fn atendida_pide_el_chat_al_frente_y_input_despues_de_empezar_la_espera() {
        // la espera empezó hace 10 s (desde 1_000, ahora 11_000)
        let (desde, ahora) = (1_000, 11_000);
        // al frente + input hace 2 s (después del inicio) -> atendida
        assert!(atendida(true, Some(2_000), desde, ahora));
        assert!(atendida(true, Some(0), desde, ahora));
        // al frente pero sin tocar nada desde antes de la espera -> te fuiste: NO atendida
        assert!(!atendida(true, Some(60_000), desde, ahora));
        assert!(!atendida(true, Some(10_001), desde, ahora));
        // no estás en ese chat -> NO atendida aunque estés tocando todo
        assert!(!atendida(false, Some(0), desde, ahora));
        assert!(!atendida(false, None, desde, ahora));
    }

    #[test]
    fn atendida_en_los_bordes_del_instante_de_inicio() {
        let (desde, ahora) = (1_000, 11_000);
        // último input justo en `desde` (inactivo = ahora - desde): no es posterior -> no atendida
        assert!(!atendida(true, Some(10_000), desde, ahora));
        // un ms después -> atendida
        assert!(atendida(true, Some(9_999), desde, ahora));
        // espera recién nacida (ahora == desde): ningún input puede ser posterior
        assert!(!atendida(true, Some(0), 5_000, 5_000));
        // reloj hacia atrás (desde > ahora): nada es posterior
        assert!(!atendida(true, Some(0), 6_000, 5_000));
    }

    #[test]
    fn atendida_sin_poder_medir_el_input_confia_en_el_frente() {
        assert!(atendida(true, None, 0, 100));
        assert!(!atendida(false, None, 0, 100));
    }

    #[test]
    fn sin_esperas_no_hay_nada_que_empujar() {
        let mut c = Cola::nueva(30 * MIN);
        assert!(c.esperas_a_empujar(&todas).is_empty());
        assert!(!c.hay_esperas_sin_empujar());
    }

    #[test]
    fn en_frente_se_anota_solo_con_push_y_el_usuario_quieto() {
        assert!(encolar_en_frente(Some(ACTIVO_MS), true)); // justo en el umbral: quieto
        assert!(encolar_en_frente(Some(10 * MIN), true));
        assert!(!encolar_en_frente(Some(ACTIVO_MS - 1), true)); // activo: ya lo estás viendo
        assert!(!encolar_en_frente(Some(0), true));
        assert!(!encolar_en_frente(None, true)); // sin medir: se confía en el frente
        assert!(!encolar_en_frente(Some(10 * MIN), false)); // sin celular no hay para qué
    }

    #[test]
    fn misma_espera_solo_si_no_hubo_input_desde_que_empezo() {
        let (desde, ahora) = (1_000, 11_000);
        assert!(misma_espera(Some(10_000), desde, ahora)); // último input justo en `desde`: no es posterior
        assert!(misma_espera(Some(60_000), desde, ahora));
        assert!(!misma_espera(Some(9_999), desde, ahora)); // input posterior: la contestaste
        assert!(!misma_espera(Some(0), desde, ahora));
        assert!(misma_espera(None, desde, ahora)); // sin datos: conservador
        assert!(misma_espera(Some(1), 6_000, 5_000)); // reloj hacia atrás: nada posterior que medir
    }

    #[test]
    fn entra_en_cola_segun_clase_origen_y_push() {
        let ventana = Origen::Ventana { hwnd: 1, titulo: String::new() };
        for push in [true, false] {
            assert!(entra_en_cola(Clase::Espera, &ventana, push));
            assert!(entra_en_cola(Clase::Termino, &ventana, push));
            assert!(!entra_en_cola(Clase::Termino, &Origen::Ninguno, push));
        }
        assert!(entra_en_cola(Clase::Espera, &Origen::Ninguno, true));
        assert!(!entra_en_cola(Clase::Espera, &Origen::Ninguno, false));
    }

    #[test]
    fn un_chat_de_delta_entra_en_la_cola_y_el_atajo_lo_alcanza() {
        let delta = Origen::Delta { hilo: "h-1".into() };
        for push in [true, false] {
            assert!(entra_en_cola(Clase::Termino, &delta, push));
            assert!(entra_en_cola(Clase::Espera, &delta, push));
        }
    }

    #[test]
    fn sin_push_una_espera_sin_origen_no_entra_y_saca_a_la_vieja() {
        let mut c = Cola::nueva(30 * MIN).con_push(false);
        c.agregar(sin_origen("z", Clase::Espera, 3));
        assert!(c.vacia());
        c.agregar(entrada("z", Clase::Espera, 4));
        c.agregar(sin_origen("z", Clase::Espera, 5));
        assert!(c.vacia());
        c.agregar(entrada("a", Clase::Espera, 6)); // con origen sí entra
        assert_eq!(claves(&c), ["a"]);
    }

    #[test]
    fn duplicado_con_el_usuario_ausente_se_funde_y_empuja_una_sola_vez() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar_con_presencia(entrada("a", Clase::Espera, 0), Some(5 * MIN));
        assert_eq!(c.esperas_a_empujar(&todas).len(), 1);
        c.agregar_con_presencia(entrada("a", Clase::Espera, 2_000), Some(5 * MIN + 2_000));
        assert_eq!((c.entradas().len(), c.entradas()[0].desde_ms), (1, 0));
        assert!(c.esperas_a_empujar(&todas).is_empty());
    }

    #[test]
    fn contestada_y_nueva_espera_empieza_de_cero() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar_con_presencia(entrada("a", Clase::Espera, 0), Some(0));
        // hubo input hace 1 s, la espera vieja empezó hace 10 s: la contestaste
        c.agregar_con_presencia(entrada("a", Clase::Espera, 10_000), Some(1_000));
        assert_eq!((c.entradas().len(), c.entradas()[0].desde_ms), (1, 10_000));
    }

    #[test]
    fn nueva_espera_tras_un_push_con_input_de_por_medio_puede_empujar_de_nuevo() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar(entrada("a", Clase::Espera, 0));
        assert_eq!(c.esperas_a_empujar(&todas).len(), 1);
        c.agregar_con_presencia(entrada("a", Clase::Espera, 600_000), Some(30_000));
        let otra = c.esperas_a_empujar(&todas);
        assert_eq!((otra.len(), otra[0].desde_ms), (1, 600_000));
    }

    #[test]
    fn sin_datos_de_presencia_el_duplicado_se_funde() {
        let mut c = Cola::nueva(30 * MIN);
        c.agregar_con_presencia(entrada("a", Clase::Espera, 0), None);
        c.esperas_a_empujar(&todas);
        c.agregar_con_presencia(entrada("a", Clase::Espera, 9_000), None);
        assert_eq!(c.entradas()[0].desde_ms, 0);
        assert!(c.esperas_a_empujar(&todas).is_empty());
    }
}
