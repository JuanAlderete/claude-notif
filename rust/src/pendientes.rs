//! Pedidos de permiso en vuelo: cada uno se resuelve UNA sola vez (la primera decisión gana). Las tarjetas y el
//! pipe hablan a través de este registro: la interfaz resuelve, el hilo de cada conexión espera.

use crate::permiso::Decision;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Cuánto se conserva una decisión ya resuelta, para que un hook que se engancha tarde la encuentre.
const RETENCION_MS: u64 = 60_000;

#[derive(Debug, PartialEq, Eq)]
pub enum Estado {
    /// Sin decidir; vence en `vence_ms`.
    Pendiente(u64),
    Resuelto(Decision),
    /// Sin decidir y ya pasó su plazo.
    Vencido,
    Desconocido,
}

struct Entrada {
    id: u64,
    sesion: String,
    vence_ms: u64,
    decision: Option<Decision>,
}

#[derive(Default)]
pub struct Registro {
    entradas: Vec<Entrada>,
}

impl Registro {
    pub const fn nuevo() -> Self {
        Registro { entradas: Vec::new() }
    }

    /// Anota un pedido pendiente. Un id repetido reemplaza al anterior.
    pub fn registrar(&mut self, id: u64, sesion: &str, ahora_ms: u64, espera_ms: u64) {
        self.purgar(ahora_ms);
        self.entradas.retain(|e| e.id != id);
        self.entradas.push(Entrada { id, sesion: sesion.to_string(), vence_ms: ahora_ms.saturating_add(espera_ms), decision: None });
    }

    /// Resuelve si seguía pendiente. true solo para la primera decisión.
    pub fn resolver(&mut self, id: u64, d: Decision) -> bool {
        match self.entradas.iter_mut().find(|e| e.id == id && e.decision.is_none()) {
            Some(e) => {
                e.decision = Some(d);
                true
            }
            None => false,
        }
    }

    /// Resuelve todos los pendientes de una sesión salvo `salvo`. Devuelve los ids resueltos.
    pub fn resolver_sesion(&mut self, sesion: &str, salvo: u64, d: Decision) -> Vec<u64> {
        self.resolver_donde(d, |e| e.sesion == sesion && e.id != salvo)
    }

    /// Resuelve todos los pendientes (cierre del popup). Devuelve los ids resueltos.
    pub fn resolver_todo(&mut self, d: Decision) -> Vec<u64> {
        self.resolver_donde(d, |_| true)
    }

    fn resolver_donde(&mut self, d: Decision, filtro: impl Fn(&Entrada) -> bool) -> Vec<u64> {
        let mut resueltos = vec![];
        for e in self.entradas.iter_mut().filter(|e| e.decision.is_none() && filtro(e)) {
            e.decision = Some(d);
            resueltos.push(e.id);
        }
        resueltos
    }

    pub fn consultar(&self, id: u64, ahora_ms: u64) -> Estado {
        match self.entradas.iter().find(|e| e.id == id) {
            None => Estado::Desconocido,
            Some(Entrada { decision: Some(d), .. }) => Estado::Resuelto(*d),
            Some(e) if ahora_ms >= e.vence_ms => Estado::Vencido,
            Some(e) => Estado::Pendiente(e.vence_ms),
        }
    }

    /// Descarta lo resuelto hace más de la retención.
    fn purgar(&mut self, ahora_ms: u64) {
        self.entradas.retain(|e| e.vence_ms.saturating_add(RETENCION_MS) > ahora_ms);
    }

    #[cfg(test)]
    pub fn cantidad(&self) -> usize {
        self.entradas.len()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Esperado {
    Decision(Decision),
    /// Este hilo fue el que vio vencer el pedido (y lo resolvió sin decisión): le toca avisar a la interfaz.
    Vencido,
    Desconocido,
}

/// El registro compartido entre hilos, con el aviso para despertar a quien espera.
pub struct Pendientes {
    registro: Mutex<Registro>,
    cambio: Condvar,
}

pub fn ahora_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).ok().and_then(|d| u64::try_from(d.as_millis()).ok()).unwrap_or(0)
}

impl Pendientes {
    pub const fn nuevo() -> Self {
        Pendientes { registro: Mutex::new(Registro::nuevo()), cambio: Condvar::new() }
    }

    fn registro(&self) -> MutexGuard<'_, Registro> {
        self.registro.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Anota un pedido nuevo. Los pedidos viejos de la misma sesión quedan sin decisión: Claude ya pasó a otra cosa.
    pub fn registrar(&self, id: u64, sesion: &str, espera_ms: u64) {
        {
            let mut r = self.registro();
            if !sesion.is_empty() {
                r.resolver_sesion(sesion, id, Decision::SinDecision);
            }
            r.registrar(id, sesion, ahora_ms(), espera_ms);
        }
        self.cambio.notify_all();
    }

    pub fn resolver(&self, id: u64, d: Decision) -> bool {
        let resuelto = self.registro().resolver(id, d);
        self.cambio.notify_all();
        resuelto
    }

    pub fn resolver_todo(&self, d: Decision) -> usize {
        let n = self.registro().resolver_todo(d).len();
        self.cambio.notify_all();
        n
    }

    /// Bloquea hasta que el pedido se resuelva, venza o se sepa que no existe.
    pub fn esperar(&self, id: u64) -> Esperado {
        let mut registro = self.registro();
        loop {
            let ahora = ahora_ms();
            match registro.consultar(id, ahora) {
                Estado::Resuelto(d) => return Esperado::Decision(d),
                Estado::Desconocido => return Esperado::Desconocido,
                Estado::Vencido => {
                    registro.resolver(id, Decision::SinDecision);
                    self.cambio.notify_all();
                    return Esperado::Vencido;
                }
                Estado::Pendiente(vence) => {
                    let resto = Duration::from_millis(vence.saturating_sub(ahora));
                    registro = self.cambio.wait_timeout(registro, resto).unwrap_or_else(|e| e.into_inner()).0;
                }
            }
        }
    }

}

/// El registro del proceso del popup.
pub static PENDIENTES: Pendientes = Pendientes::nuevo();

// Modos de falla:
// - Doble resolución: solo la primera cuenta; un id desconocido no resuelve nada.
// - Cierre del popup: resolver_todo deja todo resuelto y no pisa lo ya decidido.
// - Reemplazo por sesión: resuelve los viejos de esa sesión, nunca el nuevo ni los de otra sesión.
// - Vencimiento: un pedido sin decidir pasado su plazo es Vencido; lo resuelto se conserva un rato y después se purga.
// - Espera concurrente: la decisión llega desde otro hilo; vencer despierta a quien espera; id desconocido no bloquea.
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn con(ids: &[(u64, &str)]) -> Registro {
        let mut r = Registro::nuevo();
        for (id, s) in ids {
            r.registrar(*id, s, 1_000, 5_000);
        }
        r
    }

    #[test]
    fn un_pedido_registrado_esta_pendiente_hasta_su_plazo() {
        let r = con(&[(1, "a")]);
        assert_eq!(r.consultar(1, 1_000), Estado::Pendiente(6_000));
        assert_eq!(r.consultar(1, 5_999), Estado::Pendiente(6_000));
        assert_eq!(r.consultar(1, 6_000), Estado::Vencido);
        assert_eq!(r.consultar(1, 9_000), Estado::Vencido);
    }

    #[test]
    fn un_id_desconocido_no_existe() {
        assert_eq!(con(&[(1, "a")]).consultar(2, 1_000), Estado::Desconocido);
        assert_eq!(Registro::nuevo().consultar(0, 0), Estado::Desconocido);
    }

    #[test]
    fn se_resuelve_una_sola_vez() {
        let mut r = con(&[(1, "a")]);
        assert!(r.resolver(1, Decision::Permitir));
        assert!(!r.resolver(1, Decision::Rechazar));
        assert!(!r.resolver(1, Decision::Permitir));
        assert_eq!(r.consultar(1, 1_000), Estado::Resuelto(Decision::Permitir));
    }

    #[test]
    fn resolver_un_id_desconocido_no_hace_nada() {
        let mut r = con(&[(1, "a")]);
        assert!(!r.resolver(9, Decision::Permitir));
        assert_eq!(r.consultar(1, 1_000), Estado::Pendiente(6_000));
    }

    #[test]
    fn lo_resuelto_queda_resuelto_aunque_pase_el_plazo() {
        let mut r = con(&[(1, "a")]);
        r.resolver(1, Decision::Rechazar);
        assert_eq!(r.consultar(1, 99_000), Estado::Resuelto(Decision::Rechazar));
    }

    #[test]
    fn resolver_todo_deja_todo_resuelto_sin_pisar_lo_decidido() {
        let mut r = con(&[(1, "a"), (2, "b"), (3, "c")]);
        r.resolver(2, Decision::Permitir);
        assert_eq!(r.resolver_todo(Decision::SinDecision), vec![1, 3]);
        assert_eq!(r.consultar(1, 1_000), Estado::Resuelto(Decision::SinDecision));
        assert_eq!(r.consultar(2, 1_000), Estado::Resuelto(Decision::Permitir));
        assert_eq!(r.consultar(3, 1_000), Estado::Resuelto(Decision::SinDecision));
        assert_eq!(r.resolver_todo(Decision::SinDecision), Vec::<u64>::new());
    }

    #[test]
    fn el_reemplazo_por_sesion_resuelve_los_viejos_y_no_el_nuevo() {
        let mut r = con(&[(1, "a"), (2, "a"), (3, "b"), (4, "a")]);
        assert_eq!(r.resolver_sesion("a", 4, Decision::SinDecision), vec![1, 2]);
        assert_eq!(r.consultar(4, 1_000), Estado::Pendiente(6_000));
        assert_eq!(r.consultar(3, 1_000), Estado::Pendiente(6_000));
        assert_eq!(r.resolver_sesion("zzz", 0, Decision::SinDecision), Vec::<u64>::new());
    }

    #[test]
    fn un_id_repetido_reemplaza_al_anterior() {
        let mut r = con(&[(1, "a")]);
        r.resolver(1, Decision::Permitir);
        r.registrar(1, "a", 2_000, 5_000);
        assert_eq!(r.consultar(1, 2_000), Estado::Pendiente(7_000));
        assert_eq!(r.cantidad(), 1);
    }

    #[test]
    fn lo_resuelto_se_purga_pasada_la_retencion_y_lo_pendiente_no() {
        let mut r = con(&[(1, "a"), (2, "b")]);
        r.resolver(1, Decision::Permitir);
        r.registrar(3, "c", 1_000 + RETENCION_MS - 1, 5_000); // todavía retiene el 1
        assert_eq!(r.consultar(1, 1_000), Estado::Resuelto(Decision::Permitir));
        r.registrar(4, "d", 1_000 + 5_000 + RETENCION_MS, 5_000); // ya pasó la retención
        assert_eq!(r.consultar(1, 0), Estado::Desconocido);
        assert_eq!(r.consultar(2, 0), Estado::Desconocido, "el pendiente vencido y viejo también se va");
        assert_eq!(r.cantidad(), 2);
    }

    #[test]
    fn esperar_devuelve_la_decision_que_llega_desde_otro_hilo() {
        let p = Arc::new(Pendientes::nuevo());
        p.registrar(1, "a", 10_000);
        let hilo = {
            let p = Arc::clone(&p);
            std::thread::spawn(move || p.esperar(1))
        };
        std::thread::sleep(Duration::from_millis(30));
        assert!(p.resolver(1, Decision::Permitir));
        assert_eq!(hilo.join().unwrap(), Esperado::Decision(Decision::Permitir));
    }

    #[test]
    fn esperar_lo_ya_resuelto_vuelve_enseguida_y_cualquiera_lo_lee() {
        let p = Pendientes::nuevo();
        p.registrar(1, "a", 10_000);
        p.resolver(1, Decision::Rechazar);
        assert_eq!(p.esperar(1), Esperado::Decision(Decision::Rechazar));
        assert_eq!(p.esperar(1), Esperado::Decision(Decision::Rechazar));
    }

    #[test]
    fn al_vencer_avisa_una_sola_vez_y_despues_es_sin_decision() {
        let p = Pendientes::nuevo();
        p.registrar(1, "a", 40);
        let t = std::time::Instant::now();
        assert_eq!(p.esperar(1), Esperado::Vencido);
        assert!(t.elapsed() < Duration::from_secs(2));
        assert_eq!(p.esperar(1), Esperado::Decision(Decision::SinDecision));
        assert!(!p.resolver(1, Decision::Permitir), "después de vencer ya no se puede permitir");
    }

    #[test]
    fn un_id_desconocido_no_bloquea() {
        assert_eq!(Pendientes::nuevo().esperar(77), Esperado::Desconocido);
    }

    #[test]
    fn resolver_todo_despierta_a_los_que_esperan() {
        let p = Arc::new(Pendientes::nuevo());
        p.registrar(1, "a", 10_000);
        p.registrar(2, "b", 10_000);
        let hilos: Vec<_> = [1u64, 2]
            .into_iter()
            .map(|id| {
                let p = Arc::clone(&p);
                std::thread::spawn(move || p.esperar(id))
            })
            .collect();
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(p.resolver_todo(Decision::SinDecision), 2);
        for h in hilos {
            assert_eq!(h.join().unwrap(), Esperado::Decision(Decision::SinDecision));
        }
    }

    #[test]
    fn un_pedido_nuevo_de_la_misma_sesion_resuelve_al_viejo() {
        let p = Pendientes::nuevo();
        p.registrar(1, "a", 10_000);
        p.registrar(2, "b", 10_000);
        p.registrar(3, "a", 10_000);
        assert_eq!(p.esperar(1), Esperado::Decision(Decision::SinDecision));
        assert!(p.resolver(2, Decision::Permitir), "otra sesión sigue pendiente");
        assert!(p.resolver(3, Decision::Permitir), "el nuevo sigue pendiente");
    }

    #[test]
    fn sin_sesion_no_se_pisan_entre_si() {
        let p = Pendientes::nuevo();
        p.registrar(1, "", 10_000);
        p.registrar(2, "", 10_000);
        assert!(p.resolver(1, Decision::Permitir));
    }
}
